#!/usr/bin/env node
// 本家のサーバーと、同じ文書について同じ要求を送り、答えを比べる。使い方は README.md。

import { spawn } from 'node:child_process'
import { existsSync, readdirSync, readFileSync, realpathSync, statSync } from 'node:fs'
import { basename, dirname, extname, join, relative } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { isDeepStrictEqual, parseArgs } from 'node:util'

const HERE = dirname(fileURLToPath(import.meta.url))
const SUFFIXES = new Set(['.sh', '.bash', '.inc', '.command', '.bats', '.zsh'])
// 1 つの答えを待つ時間。本家は 1 つずつ答えるので、まとめて送った分を含む。
const PATIENCE = 60_000
// 文書を開いてから、本家が誤りを送るまでの時間。
const OPEN_PATIENCE = 20_000
// 名前の変更を待つ時間。本家は、`source` の輪があると終わらない。
const RENAME_PATIENCE = 5_000
const NEW_NAME = 'renamed_by_oracle'

class Server {
  constructor(name, command, root, settings) {
    this.name = name
    this.command = command
    this.last = 0
    this.pending = new Map()
    this.diagnostics = new Map()
    this.waiting = []
    this.logs = []
    this.input = Buffer.alloc(0)
    this.process = spawn(command[0], command.slice(1), { stdio: ['pipe', 'pipe', 'ignore'] })
    this.process.stdout.on('data', (data) => this.read(data))
    this.process.on('error', (error) => this.stop(error))
    this.process.on('exit', (code) => this.stop(new Error(`${name} が終わった（${code}）`)))
    this.process.stdin.on('error', () => {})
    this.root = root
    this.settings = settings
  }

  stop(error) {
    this.ended ??= error
    for (const { reject } of this.pending.values()) reject(error)
    this.pending.clear()
    this.check()
  }

  read(data) {
    this.input = Buffer.concat([this.input, data])
    for (;;) {
      const end = this.input.indexOf('\r\n\r\n')
      if (end < 0) return
      const length = Number(/Content-Length: (\d+)/i.exec(this.input.toString('latin1', 0, end))[1])
      if (this.input.length < end + 4 + length) return
      const body = this.input.toString('utf8', end + 4, end + 4 + length)
      this.input = this.input.subarray(end + 4 + length)
      this.take(JSON.parse(body))
    }
  }

  take(message) {
    if (message.method === undefined) {
      const asked = this.pending.get(message.id)
      this.pending.delete(message.id)
      asked?.resolve(message.error ? { error: message.error.message } : message.result)
    } else if (message.id !== undefined) {
      this.write({ id: message.id, result: null })
    } else if (message.method === 'textDocument/publishDiagnostics') {
      this.diagnostics.set(message.params.uri, message.params.diagnostics)
    } else if (message.method === 'window/logMessage') {
      this.logs.push(message.params.message)
    }
    this.check()
  }

  check() {
    this.waiting = this.waiting.filter((one) => !one())
  }

  /** `condition` が真になるまで待つ。 */
  until(condition, what, patience = PATIENCE) {
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        reject(new Error(`${this.name} が、待っても${what}`))
      }, patience)
      const settle = () => {
        if (!this.ended && !condition()) return false
        clearTimeout(timer)
        if (this.ended) reject(this.ended)
        else resolve()
        return true
      }
      if (!settle()) this.waiting.push(settle)
    })
  }

  write(message) {
    const body = Buffer.from(JSON.stringify({ jsonrpc: '2.0', ...message }))
    this.process.stdin.write(`Content-Length: ${body.length}\r\n\r\n`)
    this.process.stdin.write(body)
  }

  notify(method, params) {
    this.write({ method, params })
  }

  ask(method, params, patience = PATIENCE) {
    if (this.ended) return Promise.reject(this.ended)
    const id = ++this.last
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        reject(new Error(`${this.name} が ${method} に応えない: ${JSON.stringify(params)}`))
      }, patience)
      const ending = (settle) => (value) => {
        clearTimeout(timer)
        settle(value)
      }
      this.pending.set(id, { resolve: ending(resolve), reject: ending(reject) })
      this.write({ id, method, params })
    })
  }

  async start() {
    const uri = uriOf(this.root)
    const { capabilities } = await this.ask('initialize', {
      processId: process.pid,
      rootUri: uri,
      workspaceFolders: [{ uri, name: basename(this.root) }],
      initializationOptions: this.settings,
      locale: 'en',
      capabilities: {
        workspace: { workspaceFolders: true },
        textDocument: {
          completion: { completionItem: { snippetSupport: true, documentationFormat: ['markdown'] } },
          hover: { contentFormat: ['markdown'] },
          publishDiagnostics: { tagSupport: { valueSet: [1, 2] } },
          codeAction: {
            codeActionLiteralSupport: { codeActionKind: { valueSet: ['quickfix'] } },
          },
          rename: { prepareSupport: true },
        },
      },
    })
    this.pulls = capabilities.diagnosticProvider !== undefined
    this.notify('initialized', {})
    // 誤りを自分から送るサーバー（本家）は、裏で読み終えたことを記録で知らせる。
    if (!this.pulls) {
      const ending = /BackgroundAnalysis: (Completed after|skipping)/
      await this.until(() => this.logs.some((log) => ending.test(log)), '索引を作り終えない')
    }
  }

  async open(uri, text) {
    this.diagnostics.delete(uri)
    const textDocument = { uri, languageId: 'shellscript', version: 1, text }
    this.notify('textDocument/didOpen', { textDocument })
    if (this.pulls) {
      const report = await this.ask('textDocument/diagnostic', { textDocument: { uri } })
      return report.items
    }
    await this.until(() => this.diagnostics.has(uri), `${uri} の誤りを送らない`, OPEN_PATIENCE)
    return this.diagnostics.get(uri)
  }

  async learn(paths) {
    for (const path of paths) {
      const textDocument = { uri: uriOf(path) }
      const opened = { ...textDocument, languageId: 'shellscript', version: 0, text: readFileSync(path, 'utf8') }
      this.notify('textDocument/didOpen', { textDocument: opened })
      this.notify('textDocument/didClose', { textDocument })
    }
    await this.ask('workspace/symbol', { query: '' })
  }

  async finish() {
    await this.ask('shutdown').catch(() => {})
    this.notify('exit')
    setTimeout(() => this.process.kill(), 2000).unref()
  }
}

function uriOf(path) {
  return pathToFileURL(path).href
}

/** `root` の中の、比べるファイル。 */
function* scripts(root) {
  for (const entry of readdirSync(root, { withFileTypes: true })) {
    const path = join(root, entry.name)
    if (entry.isDirectory() && entry.name !== 'node_modules' && !entry.name.startsWith('.')) {
      yield* scripts(path)
    } else if (entry.isFile() && isScript(path)) {
      yield path
    }
  }
}

function isScript(path) {
  if (extname(path)) return SUFFIXES.has(extname(path))
  return /^#!.*sh\b/.test(readFileSync(path, 'utf8').split('\n', 1)[0])
}

/** 語と記号の、始まりと終わり。多ければ、均等に間引く。 */
function placesIn(text, limit) {
  const places = []
  text.split('\n').forEach((content, line) => {
    for (const match of content.matchAll(/[\p{L}\p{N}_]+|[^\p{L}\p{N}_\s]+/gu)) {
      const [start, end] = [match.index, match.index + match[0].length]
      places.push({ word: match[0], line, start, end, content })
    }
  })
  const step = Math.max(1, places.length / limit)
  const count = Math.min(places.length, limit)
  return Array.from({ length: count }, (_, at) => places[Math.floor(at * step)])
}

function apply(text, edits) {
  const starts = [0]
  for (const match of text.matchAll(/\n/g)) starts.push(match.index + 1)
  const offset = ({ line, character }) =>
    line >= starts.length ? text.length : Math.min(starts[line] + character, text.length)
  const ordered = edits
    .map((edit, at) => ({ ...edit, at, from: offset(edit.range.start), to: offset(edit.range.end) }))
    .sort((a, b) => a.from - b.from || a.at - b.at)
  let result = ''
  let last = 0
  for (const { from, to, newText } of ordered) {
    result += text.slice(last, from) + newText
    last = to
  }
  return result + text.slice(last)
}

const show = ({ start, end }) => `${start.line}:${start.character}-${end.line}:${end.character}`
const place = (root) => (found) => `${relative(root, fileURLToPath(found.uri))} ${show(found.range)}`
const sorted = (list) => [...list].sort()
const listed = (answer) => (Array.isArray(answer) ? answer : answer ? [answer] : [])

/** 答えの、話し方の違いを除いたもの。空の答えは `null`。 */
function readers(root) {
  const editsOf = (edit) => {
    const changes = { ...edit?.changes }
    for (const { textDocument, edits } of edit?.documentChanges ?? []) changes[textDocument.uri] = edits
    return Object.entries(changes).flatMap(([uri, edits]) =>
      edits.map(({ range, newText }) => `${place(root)({ uri, range })} ${JSON.stringify(newText)}`),
    )
  }
  const symbols = (answer) =>
    listed(answer).map((one) => `${one.kind} ${one.name} ${place(root)(one.location)}`)
  return {
    diagnostics: (answer) =>
      answer.map(({ range, code, severity, message, source, tags }) =>
        [show(range), severity, source, code, message, ...(tags ?? [])].join(' '),
      ),
    documentSymbol: symbols,
    'workspace/symbol': symbols,
    // 本家は、`source` の輪があると、同じ場所を 2 度返す。
    definition: (answer) => [...new Set(listed(answer).map(place(root)))],
    references: (answer) => listed(answer).map(place(root)),
    documentHighlight: (answer) => listed(answer).map(({ range }) => show(range)),
    prepareRename: (answer) => (answer ? [show(answer.range ?? answer)] : []),
    rename: editsOf,
    hover: (answer) => {
      const contents = answer?.contents
      const text = contents?.value ?? contents
      // 行末の空白、コードブロックの終わりの前の空行は、表示にほとんど関わらない。
      const plain = text?.replace(/^``` +/gm, '```').replace(/[ \t]+$/gm, '')
      return plain ? [plain.replace(/\n+```$/, '\n```').trim()] : []
    },
    completion: (answer) =>
      [...new Set((answer?.items ?? answer ?? []).map(({ kind, label }) => `${kind} ${label}`))],
    codeAction: (answer) =>
      listed(answer).map(({ title, edit }) => `${title}: ${sorted(editsOf(edit))}`),
  }
}

function commonLength(a, b) {
  let at = 0
  while (at < a.length && a[at] === b[at]) at++
  return at
}

/** 同じか、どちらかだけが空か、違うか。 */
class Tally {
  constructor(shown) {
    this.shown = shown
    this.counts = new Map()
    this.examples = new Map()
  }

  add(method, where, upstream, ours) {
    const [before, after] = [upstream, ours].map((answer) => (answer.error ? [answer.error] : answer))
    const pair = [sorted(before), sorted(after)]
    let outcome = '違う'
    if (isDeepStrictEqual(...pair)) outcome = before.length ? '同じ' : 'どちらも空'
    else if (!after.length) outcome = 'こちらだけ空'
    else if (!before.length) outcome = '本家だけ空'
    this.count(method, outcome)
    if (outcome === '同じ' || outcome === 'どちらも空') return
    const key = `${method}: ${outcome}`
    const examples = this.examples.get(key) ?? []
    examples.push({ where, only: pair.map((one, at) => one.filter((item) => !pair[1 - at].includes(item))) })
    this.examples.set(key, examples)
  }

  count(method, outcome) {
    const counts = this.counts.get(method) ?? {}
    counts[outcome] = (counts[outcome] ?? 0) + 1
    this.counts.set(method, counts)
  }

  /** `name` が応えず、比べられなかった。 */
  hung(method, where, name) {
    this.count(method, `${name}が応えない`)
    console.log(`${name}が応えないので、起動し直した: ${method} ${where}`)
  }

  get differs() {
    return this.examples.size > 0
  }

  print() {
    for (const [key, examples] of this.examples) {
      console.log(`\n## ${key}（${examples.length}）`)
      for (const { where, only } of examples.slice(0, this.shown)) {
        console.log(`- ${where}`)
        // 長い文は、初めて違う所の少し前から。
        const isPair = only.every((items) => items.length === 1)
        const from = isPair ? Math.max(0, commonLength(only[0][0], only[1][0]) - 40) : 0
        only.forEach((items, at) => {
          for (const item of items.slice(0, 5)) {
            const shown = item.slice(from, from + 300).replaceAll('\n', '⏎')
            console.log(`    ${at ? 'こちら' : '本家  '} ${from ? '…' : ''}${shown}`)
          }
          if (items.length > 5) console.log(`    ${at ? 'こちら' : '本家  '} …ほか ${items.length - 5}`)
        })
      }
      if (examples.length > this.shown) console.log(`- …ほか ${examples.length - this.shown}`)
    }
    console.log()
    console.table(Object.fromEntries(this.counts))
  }
}

async function compareFile(servers, root, path, paths, options, tally) {
  const text = readFileSync(path, 'utf8')
  const uri = uriOf(path)
  const name = relative(root, path)
  const read = readers(root)
  const textDocument = { uri }
  const both = (method, params) => Promise.all(servers.map((server) => server.ask(method, params)))
  const reading = (method, answer) => (answer?.error ? answer : read[method](answer))
  const compare = async (method, where, params) => {
    const answers = await both(`textDocument/${method}`, { textDocument, ...params })
    tally.add(method, `${name}${where}`, ...answers.map((answer) => reading(method, answer)))
  }

  const opened = await Promise.allSettled(servers.map((server) => server.open(uri, text)))
  const silent = opened.findIndex(({ status }) => status === 'rejected')
  if (silent >= 0) {
    tally.hung('diagnostics', name, servers[silent].name)
    await restart(servers, silent, paths)
    return
  }
  const found = opened.map(({ value }) => value)
  tally.add('diagnostics', name, ...found.map(read.diagnostics))
  // 誤りごとに、その範囲のコードアクション。本家は `data` の番号で選ぶので、それぞれの誤りを渡す。
  const at = (item) => `${show(item.range)} ${item.code}`
  const pairs = found[0].map((item) => [item, found[1].find((other) => at(other) === at(item))])
  for (const pair of pairs.filter(([, other]) => other)) {
    const answers = await Promise.all(
      servers.map((server, index) =>
        server.ask('textDocument/codeAction', {
          textDocument,
          range: pair[index].range,
          context: { diagnostics: [pair[index]] },
        }),
      ),
    )
    // こちらは範囲で選ぶので、同じ範囲の、ほかの規則のものを除く。
    const about = (action) => action.includes(`SC${String(pair[0].code).replace('SC', '')}`)
    const actions = answers.map((answer) => reading('codeAction', answer))
    for (const [index, action] of actions.entries()) {
      if (Array.isArray(action)) actions[index] = action.filter(about)
    }
    tally.add('codeAction', `${name} ${at(pair[0])}`, ...actions)
  }

  await compare('documentSymbol', '')
  for (const [tabSize, insertSpaces] of [[2, true], [4, false]]) {
    const answers = await both('textDocument/formatting', {
      textDocument,
      options: { tabSize, insertSpaces },
    })
    // 空の配列は、整形済みで変わらないこと。`null` は、整形しなかったこと。
    const after = answers.map((answer) => (answer?.error ? answer : answer ? [apply(text, answer)] : []))
    tally.add('formatting', `${name} ${JSON.stringify({ tabSize, insertSpaces })}`, ...after)
  }

  const asked = []
  const renames = []
  const hovered = new Map()
  placesIn(text, options.limit).forEach(({ word, line, start, end, content }, index) => {
    const mark = (column) => `${content.slice(0, column)}‸${content.slice(column)}`.trim().slice(0, 120)
    const [position, after] = [{ line, character: start }, { line, character: end }]
    const where = `:${line + 1}:${start + 1} ${mark(start)}`
    for (const method of ['definition', 'documentHighlight', 'prepareRename']) {
      asked.push([method, where, { position }])
    }
    for (const includeDeclaration of [true, false]) {
      asked.push(['references', where, { position, context: { includeDeclaration } }])
    }
    renames.push([where, { textDocument, position, newName: NEW_NAME }])
    // man は遅いので、同じ語は 2 度まで。
    const times = hovered.get(word) ?? 0
    hovered.set(word, times + 1)
    if (times < 2) asked.push(['hover', where, { position }])
    // すべてのコマンドが並ぶことがあり、答えが大きい。
    if (index % 4 === 0) {
      asked.push(['completion', `:${line + 1}:${end + 1} ${mark(end)}`, { position: after }])
    }
  })
  await Promise.all(asked.map((one) => compare(...one)))
  for (const [where, params] of renames) {
    const waiting = servers.map((server) => server.ask('textDocument/rename', params, RENAME_PATIENCE))
    const answers = await Promise.allSettled(waiting)
    const hung = answers.findIndex((answer) => answer.status === 'rejected')
    if (hung >= 0) {
      tally.hung('rename', `${name}${where}`, servers[hung].name)
      await restart(servers, hung, paths)
      break
    }
    tally.add('rename', `${name}${where}`, ...answers.map(({ value }) => reading('rename', value)))
  }
  for (const server of servers) server.notify('textDocument/didClose', { textDocument })
}

async function restart(servers, at, paths) {
  const { name, command, root, settings, process } = servers[at]
  process.kill('SIGKILL')
  servers[at] = new Server(name, command, root, settings)
  await servers[at].start()
  await servers[at].learn(paths)
}

async function compareRoot(root, paths, options, tally) {
  const commands = [options.upstream, options.ours]
  const names = ['本家', 'こちら']
  const servers = commands.map((command, at) => new Server(names[at], command, root, options.settings))
  try {
    await Promise.all(servers.map((server) => server.start()))
    // 一度開いたものは、閉じた後も索引に残る。開いた順で答えが変わらないよう、先にすべてを開く。
    for (const server of servers) await server.learn(paths)
    for (const path of paths) await compareFile(servers, root, path, paths, options, tally)
    for (const query of ['', 'a', 'log']) {
      const answers = await Promise.all(servers.map((server) => server.ask('workspace/symbol', { query })))
      const read = readers(root)['workspace/symbol']
      tally.add('workspace/symbol', `${basename(root)} ${JSON.stringify(query)}`, ...answers.map(read))
    }
    await Promise.all(servers.map((server) => server.finish()))
  } finally {
    for (const server of servers) server.process.kill()
  }
}

/** 実行するもの。`.js` は node で動かし、本家と同じく `start` を付ける。 */
function commandOf(path) {
  const real = realpathSync(path)
  return /\.[cm]?js$/.test(real) ? [process.execPath, real, 'start'] : [real]
}

const { values, positionals } = parseArgs({
  allowPositionals: true,
  options: {
    upstream: { type: 'string', default: join(HERE, 'node_modules/.bin/bash-language-server') },
    ours: { type: 'string', default: join(HERE, '../../target/release/bash-taso-lsp') },
    settings: { type: 'string', default: '{}' },
    limit: { type: 'string', default: '300' },
    show: { type: 'string', default: '5' },
  },
})
if (!positionals.length) {
  console.error('使い方: node compare.mjs [--upstream 本家] [--ours こちら] ファイルかディレクトリ...')
  process.exit(2)
}
for (const path of [values.upstream, values.ours]) {
  if (!existsSync(path)) {
    console.error(`サーバーがない: ${path}（用意のしかたは README.md）`)
    process.exit(2)
  }
}
const tally = new Tally(Number(values.show))
const options = {
  upstream: commandOf(values.upstream),
  ours: commandOf(values.ours),
  settings: JSON.parse(values.settings),
  limit: Number(values.limit),
}
for (const given of positionals) {
  const path = realpathSync(given)
  const isDirectory = statSync(path).isDirectory()
  const paths = isDirectory ? sorted(scripts(path)) : [path]
  await compareRoot(isDirectory ? path : dirname(path), paths, options, tally)
}
tally.print()
process.exit(tally.differs ? 1 : 0)
