# 本家との突き合わせ

[bash-language-server](https://github.com/bash-lsp/bash-language-server) 5.8.1 と、同じ文書について同じ要求を送り、答えの違いを出す。CI では動かさない。

## 用意

node 22.12 以上を使う。

```sh
cargo build --release --bins
(cd tools/oracle && npm install --ignore-scripts)
```

`package-lock.json` は、初めて取得したときにできる。`node_modules/` はコミットしない。

npm から取る代わりに、本家の clone を組み立てたもの（`pnpm install && pnpm compile`）を、`--upstream server/out/cli.js` で渡してもよい。

## 使い方

```sh
node tools/oracle/compare.mjs [設定]... ファイルかディレクトリ...
node tools/oracle/compare.mjs tests/fixtures/deploy
node tools/oracle/compare.mjs ../bash-language-server/testing/fixtures
```

| 設定 | 意味 | 既定 |
|---|---|---|
| `--upstream` | 本家の実行ファイルか `cli.js` | `node_modules/.bin/bash-language-server` |
| `--ours` | このサーバー | `target/release/bash-taso-lsp` |
| `--settings` | 両方に渡す設定（JSON） | `{}` |
| `--limit` | 1 つの文書で尋ねる位置の数。多ければ均等に間引く | 300 |
| `--show` | 種類ごとに見せる違いの数 | 5 |

ディレクトリは、そのまま作業フォルダーとして開く。渡した文書は読むだけで、書き換えない。補完は、bash-completion を通して、文書に書かれたコマンドを動かすことがあるので、信用できる文書だけを渡す。

違いがあれば終了コード 1、サーバーがないか引数が誤っていれば 2。`--upstream` と `--ours` に同じものを渡せば、道具だけを確かめられる。

## 比べ方

- 話し方だけの違い（並び、`null` と `[]`、`changes` と `documentChanges`、診断の `data`、コードブロックの書き方）は除く。
- 整形は、編集を当てた後の文で比べる。両方に shfmt がなければ、どちらも空になる。
- 補完は、候補の種類と名前だけを比べる。位置の 4 つに 1 つで尋ねる。
- コードアクションは、誤りごとに、その規則のものだけを比べる。
- 開いた順で答えが変わらないよう、初めにすべての文書を開いて閉じる。
- 本家は、`source` の輪があると応えなくなることがある。その文書の残りは比べずに、起動し直す。
