#!/usr/bin/env python3
"""サーバーに、でたらめな編集と要求を送り続ける。

    cargo build --release && python3 -I tools/fuzz/fuzz.py [--seed 種] [--count 回数] [ディレクトリ]...

ディレクトリは読むだけで、書かない。なければ `tests/fixtures/` の写しを使い、ディスクの上でも書き換える。
種ごとに 1 つのサーバーを相手にして、次を確かめる。

- どの要求にもちょうど 1 度、仕様に合う形で、決まった秒数の中で応える。落ちない。
- 範囲が文書の中にある。
- 名前の変更は、同じ名前の所だけを変え、文書を壊さず、元の名前に戻せば元の文書になる。
- 整形の編集を当てると、shfmt の出力になる。2 度目は何も変えない。
- コードアクションの編集を当てると、直すと言った誤りが減り、文書が壊れない。
- 片側だけの絵文字が残る間は、それを写した編集を返さない。
- 編集を重ねた後の答えが、同じ内容を新しいサーバーで開いたときと同じ。

`shellcheck` と `shfmt` は、`fakes.py` の偽物か、ないものを使う。`shellcheck` は、あれば本物も使う。
答えが空の機能は、確かめるものがないだけで、誤りにはならない。最後に出す、中身まで確かめた数で分かる。

誤りがあれば、種と直前の操作を出して、終了コード 1 で終わる。`--seed 種 --count 1` で、同じ操作を繰り返す。
"""

import argparse
import json
import multiprocessing
import os
import random
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
import time
from collections import Counter
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import fakes  # noqa: E402
from protocol import ROOT, Failure, Server, default_server, path_of, uri_of  # noqa: E402

# 1 つの要求にかけてよい秒数。索引を作り終えてから数える。
LIMIT = 2.0
# 外部のコマンドを待つもの。
SLOW_LIMIT = 15.0
SLOW = {"diagnostic", "codeAction", "completion", "completionItem/resolve", "formatting", "hover"}
STEPS = 80
# 一度に開く文書の数と、開く文書の大きさ。
OPENED = 6
LARGEST = 200_000

SUFFIXES = {".sh", ".bash", ".inc", ".bats", ".zsh", ".command", ""}
ADDED = [f"added{number}.sh" for number in range(3)]
PIECES = [
    "{", "}", "(", ")", "[", "]", "$", "${", "$(", "$((", "))", "((", "`", '"', "'", "$'", "\\",
    "|", "||", "&", "&&", ";", ";;", "<", ">", "<<", "<<<", "<(", "=", "+=", "!", "*", "?", "~", "#",
    "\n", "\r\n", "\r", "\t", " ", "\\\n", "\0", "\ufeff", "あ", "😀", "e\u0301", "\u2028", "👨‍👩‍👧",
    "if ", "then\n", "elif ", "else\n", "fi\n", "for a in ", "while ", "do\n", "done\n", "case $a in\n",
    "esac\n", "function f ", "f() {\n", "local a=1\n", "declare -g a=2\n", "export a\n", "unset a\n",
    "read -r a b\n", "read -ra 'a' < file\n", "mapfile -t a\n", 'echo "$a" ${a} $a\n', "a=(1 2)\n",
    "<<EOF\n$a\nEOF\n", "<<-'EOF'\n", "( a=1; echo $a )\n", '": "${a:=1}"\n', "[[ $a =~ b ]]\n",
    "source ./added0.sh\n", ". ./added1.sh\n", "source added2.sh\n", 'source "$DIR/added0.sh"\n',
    "source ./a.sh\n", "# shellcheck source=added1.sh\n", "# shellcheck disable=SC2086\n",
    "# shellcheck shell=sh\n", "#!/bin/sh\n", "echo -", "grep --", "# crash\n", "echo 😀 $a\n",
]  # fmt: skip
POINTED = ["definition", "hover", "documentHighlight", "references", "completion", "prepareRename",
           "rename"]  # fmt: skip
WHOLE = ["diagnostic", "documentSymbol", "formatting", "codeAction"]
# 索引にあるすべてのファイルを見るもの。
WIDE = {"references", "rename"}
# ほかの名前と重ならない、新しい名前。
FRESH = "renamed_by_fuzz"
NAMES = [FRESH, FRESH, FRESH, "a", "echo", "é", "$b", "_", "a-b", ""]
# サーバーの使えるコマンド。補完は、文書に書かれたコマンドを動かすことがあるので、無害なものだけにする。
COMMANDS = ["bash", "sh", "env", "cat", "col", "date", "diff", "dirname", "grep", "groff", "head", "ls",
            "man", "mandoc", "mktemp", "nroff", "sed", "sort", "tail", "tbl", "tr", "wc"]  # fmt: skip


def taso_code():
    """Taso Code の宣言のうち、サーバーの見るもの。"""
    return {
        "general": {"positionEncodings": ["utf-32", "utf-16"]},
        "workspace": {
            "configuration": True, "applyEdit": True, "executeCommand": {},
            "workspaceEdit": {"documentChanges": True, "resourceOperations": ["rename"]},
            "didChangeWatchedFiles": {"dynamicRegistration": True, "relativePatternSupport": True},
            "diagnostics": {"refreshSupport": True},
        },
        "window": {"workDoneProgress": True},
        "textDocument": {
            "synchronization": {"didSave": True},
            "completion": {"completionItem": {"snippetSupport": True}},
            "hover": {"contentFormat": ["markdown", "plaintext"]},
            "definition": {"linkSupport": True},
            "publishDiagnostics": {"dataSupport": True},
            "codeAction": {
                "codeActionLiteralSupport": {"codeActionKind": {"valueSet": ["", "quickfix"]}},
                "isPreferredSupport": True, "dataSupport": True,
            },
            "rename": {"prepareSupport": True},
        },
    }  # fmt: skip


def vscode():
    """`vscode-languageclient` の宣言のうち、サーバーの見るもの。"""
    markup = ["markdown", "plaintext"]
    kinds = {"valueSet": list(range(1, 27))}
    tags = {"valueSet": [1, 2]}
    return {
        "general": {
            "positionEncodings": ["utf-16"], "markdown": {"parser": "marked", "version": "1.1.0"},
            "staleRequestSupport": {"cancel": True, "retryOnContentModified": []},
        },
        "workspace": {
            "workspaceFolders": True, "configuration": True, "applyEdit": True,
            "didChangeConfiguration": {"dynamicRegistration": True},
            "workspaceEdit": {
                "documentChanges": True, "resourceOperations": ["create", "rename", "delete"],
                "failureHandling": "textOnlyTransactional", "normalizesLineEndings": True,
                "changeAnnotationSupport": {"groupsOnLabel": True},
            },
            "didChangeWatchedFiles": {"dynamicRegistration": True, "relativePatternSupport": True},
            "symbol": {
                "symbolKind": kinds, "tagSupport": {"valueSet": [1]},
                "resolveSupport": {"properties": ["location.range"]},
            },
            "diagnostics": {"refreshSupport": True},
        },
        "window": {"workDoneProgress": True, "showMessage": {}, "showDocument": {"support": True}},
        "textDocument": {
            "synchronization": {"dynamicRegistration": True, "didSave": True},
            "publishDiagnostics": {
                "relatedInformation": True, "tagSupport": tags, "dataSupport": True,
                "codeDescriptionSupport": True,
            },
            "diagnostic": {"relatedDocumentSupport": True, "relatedInformation": True},
            "completion": {
                "contextSupport": True, "insertTextMode": 2,
                "completionItem": {
                    "snippetSupport": True, "commitCharactersSupport": True,
                    "documentationFormat": markup, "deprecatedSupport": True,
                    "preselectSupport": True, "tagSupport": {"valueSet": [1]},
                    "insertReplaceSupport": True, "labelDetailsSupport": True,
                    "resolveSupport": {"properties": ["documentation", "detail"]},
                },
                "completionItemKind": {"valueSet": list(range(1, 26))},
            },
            "hover": {"contentFormat": markup},
            "definition": {"dynamicRegistration": True, "linkSupport": True},
            "documentSymbol": {
                "hierarchicalDocumentSymbolSupport": True, "tagSupport": {"valueSet": [1]},
                "symbolKind": kinds,
            },
            "codeAction": {
                "codeActionLiteralSupport": {"codeActionKind": {"valueSet": ["", "quickfix"]}},
                "isPreferredSupport": True, "disabledSupport": True, "dataSupport": True,
            },
            "rename": {"prepareSupport": True, "prepareSupportDefaultBehavior": 1},
        },
    }  # fmt: skip


def utf8():
    declared = vscode()
    declared["general"]["positionEncodings"] = ["utf-8", "utf-16"]
    # 設定を、知らせで受け取る相手。
    del declared["workspace"]["configuration"]
    return declared


CLIENTS = {"nothing": dict, "taso": taso_code, "vscode": vscode, "utf8": utf8}


class Document:
    def __init__(self, uri, text):
        self.uri = uri
        self.text = text
        self.version = 1


def starts_of(text):
    """それぞれの行の始まり。サーバーと同じく、`\\n` だけで区切る。"""
    return [0, *(match.end() for match in re.finditer("\n", text))]


def units(text, is_utf8):
    if is_utf8:
        return len(text.encode("utf-8", "replace"))
    return len(text) + sum(character > "\uffff" for character in text)


def position(text, offset, is_utf8):
    start = text.rfind("\n", 0, offset) + 1
    line = text.count("\n", 0, offset)
    return {"line": line, "character": units(text[start:offset], is_utf8)}


class Text:
    """範囲を確かめながら、位置に直すもの。"""

    def __init__(self, text, is_utf8):
        self.text = text
        self.starts = starts_of(text)
        self.is_utf8 = is_utf8
        self.lines = {}

    def offset(self, place):
        if place["line"] >= len(self.starts):
            raise Failure(f"文書の外の行: {place}")
        at = self.columns(place["line"]).get(place["character"])
        if at is None:
            raise Failure(f"行の外か、文字の途中の列: {place}")
        return at

    def columns(self, line):
        """行の中の、列ごとのオフセット。"""
        if line not in self.lines:
            start = self.starts[line]
            end = self.starts[line + 1] - 1 if line + 1 < len(self.starts) else len(self.text)
            column, found = 0, {}
            for at in range(start, end):
                found[column] = at
                column += units(self.text[at], self.is_utf8)
            found[column] = end
            self.lines[line] = found
        return self.lines[line]

    def range(self, found):
        start, end = self.offset(found["start"]), self.offset(found["end"])
        if start > end:
            raise Failure(f"逆さの範囲: {found}")
        return start, end

    def of(self, found):
        return self.text[slice(*self.range(found))]

    def apply(self, edits):
        ranges = sorted((*self.range(edit["range"]), at) for at, edit in enumerate(edits))
        for (_, end, _), (start, _, _) in zip(ranges, ranges[1:]):
            if end > start:
                raise Failure(f"重なる編集: {edits}")
        output, last = [], 0
        for start, end, at in ranges:
            output += [self.text[last:start], edits[at]["newText"]]
            last = end
        return "".join([*output, self.text[last:]])


def ranges_in(value):
    """答えの中の、尋ねた文書の範囲。ほかの文書を指すもの（`uri` のあるもの）は含まない。"""
    if isinstance(value, list):
        for one in value:
            yield from ranges_in(one)
    elif isinstance(value, dict):
        if "start" in value and "end" in value:
            yield value
        elif "uri" not in value:
            for key, one in value.items():
                if "targetUri" in value and key != "originSelectionRange":
                    continue
                if key not in ("changes", "documentChanges", "data"):
                    yield from ranges_in(one)


def places_in(value):
    """答えの中の、`uri` と範囲の組。"""
    if isinstance(value, list):
        for one in value:
            yield from places_in(one)
    elif isinstance(value, dict):
        if "targetUri" in value:
            yield value["targetUri"], value["targetRange"]
            yield value["targetUri"], value["targetSelectionRange"]
        elif "uri" in value and "range" in value:
            yield value["uri"], value["range"]
        else:
            for key, one in value.items():
                if key != "data":
                    yield from places_in(one)


def new_texts_in(value):
    if isinstance(value, list):
        for one in value:
            yield from new_texts_in(one)
    elif isinstance(value, dict):
        for key, one in value.items():
            if key == "newText":
                yield one
            else:
                yield from new_texts_in(one)


def difference(before, after):
    """2 つの答えの、片方だけにある要素。どちらも配列でなければ、答えの全体。"""
    lists = [one.get("result") for one in (before, after)]
    lists = [one.get("items") if isinstance(one, dict) else one for one in lists]
    if all(isinstance(one, list) for one in lists):
        written = [[json.dumps(item, ensure_ascii=False) for item in one] for one in lists]
        only = [Counter(written[0]) - Counter(written[1]), Counter(written[1]) - Counter(written[0])]
        if any(only):
            names = ("重ねた後だけ", "開き直したときだけ")
            return "\n".join(f"{name}: {list(one)[:5]}" for name, one in zip(names, only))
        return f"順序だけが違う: {written[0][:5]} {written[1][:5]}"
    return "\n".join(json.dumps(one, ensure_ascii=False)[:3000] for one in (before, after))


def items_of(completion):
    """補完の答えの候補。"""
    return completion["items"] if isinstance(completion, dict) else completion or []


def is_valid(text):
    """Bash の構文として正しいか。確かめられなければ偽。動かしはしない。"""
    bash = shutil.which("bash")
    if bash is None or "\0" in text:
        return False
    command = [bash, "--norc", "-n"]
    environment = {"PATH": os.defpath}
    checked = subprocess.run(
        command, input=text.encode("utf-8", "replace"), capture_output=True, env=environment
    )
    return checked.returncode == 0 and not checked.stderr


class Session:
    def __init__(self, seed, server, source, is_writable, scratch):
        self.random = random.Random(seed)
        self.executable = server
        self.root = source
        self.is_writable = is_writable
        self.log = []
        self.documents = {}
        # 状態の回。変わっていなければ、答えの範囲を確かめられる。
        self.stamp = 0
        self.is_ready = False
        self.slowest = (0, "")
        # 半分の回では、文書をほとんど壊さない。整形と名前の変更は、正しい文書でないと答えない。
        self.is_gentle = self.random.random() < 0.5
        # 答えの中身まで確かめた回数。
        self.checked = Counter()
        self.files = sorted(self.walk(source))
        self.others = []
        # 最後に尋ねた、文書ごとの誤り。
        self.known = {}
        # 答えの中身を確かめ始めたときの、文書ごとの版。
        self.versions = {}

        self.tools = self.random.choice(["fake"] * 6 + ["missing", "off", "real", "real"])
        if self.tools == "real" and shutil.which("shellcheck") is None:
            self.tools = "fake"
        self.environment = self.make_environment(scratch)
        self.settings = {
            "shellcheckPath": "" if self.tools == "off" else "shellcheck",
            "shfmt": {"path": "" if self.tools == "off" else "shfmt"},
            "includeAllWorkspaceSymbols": self.random.random() < 0.3,
            "enableSourceErrorDiagnostics": self.random.random() < 0.5,
        }

        self.client = self.random.choice(list(CLIENTS))
        self.capabilities = CLIENTS[self.client]()
        self.is_asked = self.capabilities.get("workspace", {}).get("configuration", False)
        self.params = {"processId": None, "rootUri": None, "capabilities": self.capabilities}
        self.kind = self.random.choice(["folder", "folder", "root", "none", "folders"])
        if self.random.random() < 0.5:
            self.params["locale"] = "ja"
        if self.kind != "none":
            self.params["rootUri"] = uri_of(source)
        if self.kind.startswith("folder"):
            inner = [path for path in sorted(source.iterdir()) if path.is_dir()]
            inner = [path for path in inner if not path.name.startswith(".")][:2]
            folders = [source, *inner] if self.kind == "folders" else [source]
            self.params["workspaceFolders"] = [
                {"uri": uri_of(folder), "name": folder.name} for folder in folders
            ]
        self.note(f"client={self.client} folders={self.kind} tools={self.tools} {self.settings}")
        self.server = self.start()
        self.is_utf8 = self.server.capabilities["positionEncoding"] == "utf-8"

    def make_environment(self, scratch):
        """サーバーの環境変数。利用者の設定とコマンドを使わない。"""
        directory, home = scratch / "bin", scratch / "home"
        directory.mkdir()
        home.mkdir()
        for name in COMMANDS:
            found = shutil.which(name)
            if found:
                (directory / name).symlink_to(found)
        if self.tools == "real":
            (directory / "shellcheck").symlink_to(shutil.which("shellcheck"))
        for name in {"fake": ["shellcheck", "shfmt"], "real": ["shfmt"]}.get(self.tools, []):
            fake = directory / name
            command = [sys.executable, "-I", str(Path(fakes.__file__).resolve()), name]
            fake.write_text(f'#!/bin/sh\nexec {shlex.join(command)} "$@"\n', "utf-8")
            fake.chmod(0o755)
        return {"PATH": str(directory), "HOME": str(home), "LC_ALL": "C.UTF-8", "TERM": "dumb"}

    def start(self):
        params = dict(self.params)
        settings = {}
        if self.is_asked:
            settings["bashIde"] = self.settings
        else:
            params["initializationOptions"] = self.settings
        return Server(self.executable, params, settings, self.environment)

    @staticmethod
    def walk(directory):
        for path in directory.iterdir():
            if path.is_symlink():
                continue
            if path.is_dir():
                if path.name not in ("node_modules", "vendor", "target") and path.name[0] != ".":
                    yield from Session.walk(path)
            elif path.suffix in SUFFIXES and path.stat().st_size <= LARGEST:
                if path.suffix or path.read_bytes().startswith(b"#!"):
                    yield path

    def note(self, line):
        self.log.append(line)

    # 文書。

    def open(self):
        """まだ開いていないファイルか、保存していない文書を開く。"""
        if self.random.random() < 0.1 or not self.files:
            uri = f"untitled:Untitled-{len(self.log)}"
            text = "".join(self.random.choice(PIECES) for _ in range(self.random.randrange(12)))
        else:
            path = self.random.choice(self.files)
            uri, text = uri_of(path), self.on_disk(path)
            if text is None:
                return
        if uri in self.documents:
            return
        document = Document(uri, text)
        self.documents[uri] = document
        self.stamp += 1
        self.note(f"open {uri}")
        self.did_open(self.server, document)

    @staticmethod
    def did_open(server, document):
        item = {"uri": document.uri, "languageId": "shellscript"}
        item.update(version=document.version, text=document.text)
        server.notify("textDocument/didOpen", {"textDocument": item})

    @staticmethod
    def did_close(server, uri):
        server.notify("textDocument/didClose", {"textDocument": {"uri": uri}})

    @staticmethod
    def on_disk(path):
        """サーバーの読めるファイルの内容。"""
        try:
            return path.read_bytes().decode("utf-8")
        except (OSError, UnicodeDecodeError):
            return None

    def close(self, document):
        del self.documents[document.uri]
        self.stamp += 1
        self.note(f"close {document.uri}")
        self.did_close(self.server, document.uri)

    def place(self, text):
        """カーソルを置ける所。半分は、名前の中か端にする。"""
        if self.random.random() < 0.6:
            start = self.random.randrange(len(text) + 1)
            name = re.compile(r"[A-Za-z_]\w*").search(text, start)
            if name:
                return self.random.randint(name.start(), name.end())
        offset = self.random.randrange(len(text) + 1)
        # 改行の `\r` の後ろには、カーソルを置けない。
        return offset - (text[offset - 1 : offset + 1] == "\r\n")

    def replacement(self, text):
        """変える範囲と、新しい内容。"""
        start = self.place(text)
        if self.is_gentle and self.random.random() < 0.97:
            # 空白とコメントと、名前の 1 文字。
            is_word = re.fullmatch(r"[a-z]\w", text[start - 1 : start + 1])
            start = start if is_word else text.rfind("\n", 0, start) + 1
            return start, start, "x" if is_word else self.random.choice(["\n", "  ", "\t", "# é\n"])
        choice = self.random.randrange(10)
        if choice < 4:
            return start, start, self.random.choice(PIECES)
        if choice < 6:
            end = min(start + self.random.randint(1, 3), len(text))
            if choice == 5:
                end = min(start + self.random.randint(1, 200), len(text))
            return start, end + (text[end - 1 : end + 1] == "\r\n"), ""
        if choice == 6:
            line = text.rfind("\n", 0, start) + 1
            end = text.find("\n", start)
            end = len(text) if end < 0 else end + 1
            return line, line, text[line:end]
        if choice == 7:
            # 終わりを切り詰める。あとで続けられるように、まれにだけ。
            return (start if self.random.random() < 0.3 else len(text)), len(text), ""
        if not self.documents:
            return start, start, "a=1\n"
        other = self.random.choice(list(self.documents.values())).text
        pasted = self.place(other)
        return start, start, other[pasted : pasted + self.random.randint(1, 300)]

    def edit(self, document):
        if not self.is_utf8 and self.random.random() < 0.05:
            return self.replace_half(document)
        changes = []
        text = document.text
        for _ in range(self.random.choice([1, 1, 1, 2, 3])):
            if self.random.random() < 0.04:
                changes.append({"text": text})
                continue
            start, end, new = self.replacement(text)
            changes.append({"range": self.range_of(text, start, end), "text": new})
            text = text[:start] + new + text[end:]
        self.change(document, text, changes)

    def range_of(self, text, start, end):
        ends = (position(text, at, self.is_utf8) for at in (start, end))
        return dict(zip(["start", "end"], ends))

    def change(self, document, text, changes):
        document.text = text
        document.version += 1
        self.stamp += 1
        self.note(f"change {document.uri} {json.dumps(changes)[:300]}")
        identifier = {"uri": document.uri, "version": document.version}
        params = {"textDocument": identifier, "contentChanges": changes}
        self.server.notify("textDocument/didChange", params)

    def replace_half(self, document):
        """絵文字の後ろの片側だけを、2 度に分けて差し替える。間は、片側だけが残る。"""
        text = document.text
        found = [at for at, character in enumerate(text) if character > "\uffff"]
        if not found:
            start = self.place(text)
            place = self.range_of(text, start, start)
            text = text[:start] + "😀" + text[start:]
            return self.change(document, text, [{"range": place, "text": "😀"}])
        at = self.random.choice(found)
        high = 0xD800 + (ord(text[at]) - 0x10000 >> 10)
        low = 0xDC00 + self.random.randrange(0x400)
        whole = chr(0x10000 + (high - 0xD800 << 10) + low - 0xDC00)
        before = position(text, at, False)
        middle = {**before, "character": before["character"] + 1}
        end = {**before, "character": before["character"] + 2}
        # 片側は、位置の上では 1 文字。
        half = text[:at] + "\ufffd" + text[at + 1 :]
        self.change(document, half, [{"range": {"start": middle, "end": end}, "text": ""}])
        for name in self.random.sample(POINTED + ["formatting"], 3):
            params = self.params_of(name, document)
            self.note(f"ask {name} {json.dumps(params)}")
            answer, _ = self.server.wait(self.server.send(f"textDocument/{name}", params), SLOW_LIMIT)
            copied = "".join(new_texts_in(answer.get("result")))
            if "\ufffd" in copied:
                raise Failure(f"片側だけの文字を写した編集: {name} {answer}")
            self.checked["half"] += 1
        change = {"range": {"start": middle, "end": middle}, "text": chr(low)}
        self.change(document, text[:at] + whole + text[at + 1 :], [change])

    def touch_disk(self):
        """ディスクの上のファイルを、書き換えるか消すか作る。"""
        path = self.random.choice(self.files)
        choice = self.random.randrange(9)
        text = self.on_disk(path)
        if choice == 0 and path.parent != self.root and path.parent.exists():
            # 中のファイルは、1 つずつ知らせない。
            path = path.parent
            shutil.rmtree(path)
            kind = 3
        elif choice < 3 and path.exists():
            path.unlink()
            kind = 3
        elif choice < 5:
            path = path.parent / self.random.choice(ADDED)
            path.parent.mkdir(parents=True, exist_ok=True)
            kind = 2 if path.exists() else 1
            path.write_bytes((self.random.choice(PIECES) + "\nadded=1\n").encode())
            if path not in self.files:
                self.files.append(path)
        else:
            text = text or ""
            start, end, new = self.replacement(text)
            path.parent.mkdir(parents=True, exist_ok=True)
            kind = 2 if path.exists() else 1
            broken = b"\xff" if self.random.random() < 0.05 else b""
            path.write_bytes((text[:start] + new + text[end:]).encode() + broken)
        self.stamp += 1
        self.note(f"disk {kind} {path}")
        changes = {"changes": [{"uri": uri_of(path), "type": kind}]}
        self.server.notify("workspace/didChangeWatchedFiles", changes)

    def change_settings(self):
        name = self.random.choice(["includeAllWorkspaceSymbols", "enableSourceErrorDiagnostics"])
        self.settings[name] = not self.settings[name]
        self.stamp += 1
        self.note(f"settings {name}={self.settings[name]}")
        written = None if self.is_asked else {"bashIde": self.settings}
        self.server.notify("workspace/didChangeConfiguration", {"settings": written})

    # 要求。

    def supports(self, name):
        return name != "codeAction" or "codeActionProvider" in self.server.capabilities

    def params_of(self, name, document):
        text = document.text
        params = {"textDocument": {"uri": document.uri}}
        if name in POINTED:
            params["position"] = position(text, self.place(text), self.is_utf8)
        if name == "references":
            params["context"] = {"includeDeclaration": self.random.random() < 0.5}
        elif name == "rename":
            params["newName"] = self.random.choice(NAMES)
        elif name == "completion" and self.random.random() < 0.3:
            params["context"] = {"triggerKind": 2, "triggerCharacter": "$"}
        elif name == "codeAction":
            items = self.diagnostics(document)
            if items and self.random.random() < 0.8:
                items = [self.random.choice(items)]
                params["range"] = items[0]["range"]
            else:
                ends = sorted([self.place(text), self.place(text)])
                params["range"] = self.range_of(text, *ends)
            params["context"] = {"diagnostics": items}
        elif name == "formatting":
            size = self.random.choice([0, 2, 4, 8, 1_000_000_000])
            params["options"] = {"tabSize": size, "insertSpaces": self.random.random() < 0.8}
        return params

    def diagnostics(self, document):
        """文書のいまの誤り。"""
        stamp, items = self.known.get(document.uri, (None, None))
        if stamp != self.stamp:
            params = {"textDocument": {"uri": document.uri}}
            items = self.server.ask("textDocument/diagnostic", params, SLOW_LIMIT)["items"]
            self.known[document.uri] = (self.stamp, items)
        return items

    def ask(self):
        """要求をいくつか続けて送り、答えを確かめる。間に編集や取り消しを挟むこともある。"""
        sent = []
        for _ in range(self.random.randint(1, 5)):
            if self.random.random() < 0.05 or not self.documents:
                query = self.random.choice(["", "a", "log", "FROM", "é", "a b"])
                number = self.server.send("workspace/symbol", {"query": query})
                sent.append((number, "symbol", None, self.stamp, None))
                continue
            document = self.random.choice(list(self.documents.values()))
            name = self.random.choice(POINTED + WHOLE + ["rename"])
            if not self.supports(name):
                continue
            params = self.params_of(name, document)
            self.note(f"ask {name} {json.dumps(params, ensure_ascii=False)}")
            number = self.server.send(f"textDocument/{name}", params)
            sent.append((number, name, document, self.stamp, params))
            if self.random.random() < 0.1:
                self.server.notify("$/cancelRequest", {"id": number})
            if self.random.random() < 0.08:
                self.edit(document)
        found = []
        for number, name, document, stamp, params in sent:
            answer = self.wait(number, name)
            if stamp == self.stamp and "result" in answer:
                found.append((name, document, params, answer["result"]))
        # 中身を確かめる間に、文書を変えて戻すことがあるので、すべてが届いてからにする。版は進む。
        self.versions = {uri: document.version for uri, document in self.documents.items()}
        for name, document, params, result in found:
            self.check(name, document, params, result)

    def wait(self, number, name):
        answer, seconds = self.server.wait(number, 2 * SLOW_LIMIT)
        if self.is_ready and seconds > self.slowest[0]:
            self.slowest = (seconds, name)
        if self.is_ready and seconds > (SLOW_LIMIT if name in SLOW else LIMIT):
            raise Failure(f"{name} に {seconds:.2f} 秒かかった")
        self.is_ready |= name in ("symbol", *WIDE)
        code = answer.get("error", {}).get("code")
        # 取り消し、内容の変化、理由のある断り。
        if code not in (None, -32800, -32801, -32803):
            raise Failure(f"{name} に誤りで応えた: {answer}")
        return answer

    def text_of(self, uri):
        if uri in self.documents:
            return self.documents[uri].text
        path = path_of(uri)
        text = path and self.on_disk(path)
        if text is None:
            raise Failure(f"ないファイルを指す: {uri}")
        return text

    def check(self, name, document, params, result):
        texts = {}
        for uri, found in places_in(result):
            if uri not in texts:
                texts[uri] = Text(self.text_of(uri), self.is_utf8)
            texts[uri].range(found)
        if not result:
            return
        self.checked[name] += 1
        if document is None:
            return
        text = Text(document.text, self.is_utf8)
        for found in ranges_in(result):
            text.range(found)
        if name == "completion":
            self.check_completion(text, params, items_of(result))
        elif name == "diagnostic":
            self.check_diagnostics(text, result["items"])
        elif name == "documentHighlight":
            # 同じ綴りだけを強調する。
            if len({text.of(one["range"]) for one in result}) != 1:
                raise Failure(f"違う綴りの強調: {result}")
        elif name == "formatting":
            self.check_formatted(document, params, text.apply(result))
        elif name == "rename":
            self.check_renamed(document, params, result)
        elif name == "codeAction":
            self.check_action(document, self.random.choice(result))

    def check_completion(self, text, params, items):
        cursor = text.offset(params["position"])
        for item in items:
            edit = item.get("textEdit")
            for key in ("range", "insert", "replace"):
                if edit and key in edit:
                    start, end = text.range(edit[key])
                    if not start <= cursor <= end or "\n" in text.text[start:end]:
                        raise Failure(f"カーソルを含まない補完: {item}")
        if items:
            item = self.random.choice(items)
            answer = self.wait(self.server.send("completionItem/resolve", item), "completionItem/resolve")
            resolved = answer["result"]
            added = ("detail", "documentation")
            if any(resolved.get(key) != item.get(key) for key in {*item, *resolved} - {*added}):
                raise Failure(f"候補の、変えてはいけない項目を変えた: {item} {resolved}")

    def check_diagnostics(self, text, items):
        if self.tools != "fake":
            return
        found = [item for item in items if item.get("code") in ("SC2086", "SC2034")]
        for item in found:
            named = text.of(item["range"])
            if named not in item["message"].rstrip(".").split():
                raise Failure(f"誤りの位置がずれている: {named!r} {item}")
        expected = Counter(f"SC{comment['code']}" for comment in fakes.comments(text.text))
        if fakes.CRASH not in text.text and found and Counter(item["code"] for item in found) != expected:
            raise Failure(f"誤りの数が違う: {items}\n{expected}")
        self.checked["diagnostic place"] += len(found)

    def check_formatted(self, document, params, after):
        """改行の種類は、元のものに戻してもよい。"""
        if self.tools in ("missing", "off"):
            raise Failure("shfmt がないのに整形した")
        expected = fakes.formatted(document.text, fakes.indentation(params["options"]))
        if expected is None or expected.replace("\r", "") != after.replace("\r", ""):
            raise Failure(f"shfmt の出力と違う:\n{document.text!r}\n{expected!r}\n{after!r}")
        self.note("format")
        with Tried(self, {document.uri: after}):
            again = self.server.ask("textDocument/formatting", params, SLOW_LIMIT)
            if again:
                raise Failure(f"2 度目の整形で変わる: {again}\n{after!r}")

    def edits_in(self, edit, versions):
        """`WorkspaceEdit` の、URI ごとの編集。`versions` は、答えの届いたときの、開いている文書の版。"""
        found = dict(edit.get("changes", {}))
        for change in edit.get("documentChanges", []):
            uri, version = change["textDocument"]["uri"], change["textDocument"]["version"]
            if version != versions.get(uri):
                raise Failure(f"文書の版が違う: {change['textDocument']}")
            found.setdefault(uri, []).extend(change["edits"])
        return found

    def check_renamed(self, document, params, result):
        new = params["newName"]
        edits = {uri: found for uri, found in self.edits_in(result, self.versions).items() if found}
        if not edits:
            return
        before = {uri: Text(self.text_of(uri), self.is_utf8) for uri in edits}
        after = {uri: before[uri].apply(edits[uri]) for uri in edits}
        self.note(f"rename {new!r} {json.dumps(edits)[:2000]}")
        names = {before[uri].of(edit["range"]) for uri in edits for edit in edits[uri]}
        if len(names) != 1 or any(edit["newText"] != new for uri in edits for edit in edits[uri]):
            raise Failure(f"違う名前を変えた: {names} {edits}")
        known = [self.on_disk(path) or "" for path in self.files]
        known += [document.text for document in self.documents.values()]
        # ほかの名前と混ざるものと、書きかけのコードでは、戻せるとは限らない。
        if new != FRESH or any(FRESH in text for text in known):
            return
        if not all(is_valid(text.text) for text in before.values()):
            return
        for uri, text in after.items():
            if not is_valid(text):
                raise Failure(f"名前の変更で壊れた: {uri}\n{text}")
        self.checked["rename kept the syntax"] += 1

        (old,) = names
        text = Text(document.text, self.is_utf8)
        cursor = text.offset(params["position"])
        own = [text.range(edit["range"]) for edit in edits.get(document.uri, [])]
        under = [start for start, end in own if start <= cursor <= end]
        if not under:
            self.checked["rename without the cursor"] += 1
            return
        shifted = under[0] + sum(len(new) - len(old) for start, _ in own if start < under[0])
        with Tried(self, after):
            place = position(after[document.uri], shifted, self.is_utf8)
            asked = {"textDocument": params["textDocument"], "position": place, "newName": old}
            answer = self.wait(self.server.send("textDocument/rename", asked), "rename")
            if "error" in answer:
                # 元の名前が `$a` を含むなど、新しい名前としては受け付けないもの。
                self.checked["rename cannot be undone"] += 1
                return
            versions = {uri: document.version for uri, document in self.documents.items()}
            back = self.edits_in(answer["result"] or {}, versions)
            texts = {uri: Text(self.text_of(uri), self.is_utf8).apply(back[uri]) for uri in back}
            for uri, text in before.items():
                if texts.get(uri) != text.text:
                    raise Failure(f"元の名前に戻らない: {uri} {old!r}\n{text.text}\n{texts.get(uri)}")
        self.checked["rename round trip"] += 1

    def check_action(self, document, action):
        """編集を 1 つ当て、直すと言った誤りが減ることを確かめてから、元に戻す。"""
        edits = self.edits_in(action["edit"], self.versions)
        if set(edits) != {document.uri}:
            raise Failure(f"ほかの文書を変えるコードアクション: {action}")
        after = Text(document.text, self.is_utf8).apply(edits[document.uri])
        self.note(f"codeAction {action['title']!r} {json.dumps(edits)[:1000]}")
        if is_valid(document.text) and not is_valid(after):
            raise Failure(f"コードアクションで壊れた: {action}\n{after}")
        # 相手の知らせていない誤りを直すものには、`diagnostics` が付かない。
        codes = {item["code"] for item in action.get("diagnostics", [])}
        codes |= set(re.findall(r"rule (SC\d+) for", action["title"]))
        if not codes:
            return

        def count(items):
            return sum(item.get("code") in codes for item in items)

        before = count(self.diagnostics(document))
        with Tried(self, {document.uri: after}):
            left = count(self.diagnostics(document))
        # 本物は、構文の誤り（SC1000 番台）があると、ほかの誤りも注釈も見ないことがある。
        is_sure = self.tools == "fake" or is_valid(document.text)
        if is_sure and all(code.startswith("SC2") for code in codes) and left >= before:
            raise Failure(f"誤りが減らない（{before} → {left}）: {action}\n{after}")
        self.checked["codeAction fixed"] += 1

    # 増分。

    def compare(self):
        """同じ内容を開き直したサーバーと、答えを比べる。"""
        self.note("compare")
        fresh = self.start()
        try:
            for document in self.documents.values():
                self.did_open(fresh, document)
            everything = self.settings["includeAllWorkspaceSymbols"]
            names = [name for name in WHOLE + POINTED * 2 if self.supports(name)]
            narrow = [] if everything else [name for name in names if name not in WIDE]
            self.compare_answers(fresh, narrow, [])
            # 索引を作る間に閉じたファイルは覚えないので、作り終えるのを待つ。
            fresh.ask("workspace/symbol", {"query": ""}, 60)
            # サーバーは、閉じたファイルと、前に `source` されていたファイルを覚えているので、すべての
            # ファイルを見る要求は、両方がすべてのファイルを知ってから比べる。
            for path in self.files:
                text = self.on_disk(path)
                if text is not None and uri_of(path) not in self.documents:
                    for server in (self.server, fresh):
                        self.did_open(server, Document(uri_of(path), text))
                        self.did_close(server, uri_of(path))
            wide = [name for name in names if everything or name in WIDE]
            self.compare_answers(fresh, wide, ["", "a"])
            fresh.finish()
        finally:
            fresh.kill()

    def compare_answers(self, fresh, names, queries):
        asked = [("workspace/symbol", {"query": query}) for query in queries]
        for document in self.documents.values():
            for name in names:
                asked.append((f"textDocument/{name}", self.params_of(name, document)))
        sent = [
            (method, params, [server.send(method, params) for server in (self.server, fresh)])
            for method, params in asked
        ]
        for method, params, numbers in sent:
            answers = []
            for server, number in zip((self.server, fresh), numbers):
                answer, _ = server.wait(number, 60)
                answer.pop("id")
                answers.append(answer)
            if answers[0] != answers[1]:
                raise Failure(
                    f"編集を重ねた後と、開き直したときで、答えが違う: {method} {params}\n"
                    + difference(*answers)
                )
            self.checked["compared"] += 1

    def run(self):
        for _ in range(3):
            self.open()
        for step in range(STEPS):
            choice = self.random.random()
            if not self.documents or choice < 0.05 and len(self.documents) < OPENED:
                self.open()
            elif choice < 0.07:
                self.close(self.random.choice(list(self.documents.values())))
            elif choice < 0.12 and self.is_writable and self.files:
                self.touch_disk()
            elif choice < 0.13:
                self.change_settings()
            elif choice < 0.55:
                self.edit(self.random.choice(list(self.documents.values())))
            else:
                self.ask()
            if step == STEPS // 2:
                self.compare()
        self.compare()
        self.server.finish()

    def kill(self):
        self.server.kill()


class Tried:
    """文書を `texts` の内容にし、終わったら元に戻す。開いていないファイルは、開いて閉じる。"""

    def __init__(self, session, texts):
        self.session = session
        self.texts = texts

    def __enter__(self):
        session = self.session
        self.opened = [uri for uri in self.texts if uri not in session.documents]
        for uri in self.opened:
            session.documents[uri] = Document(uri, self.texts[uri])
            session.stamp += 1
            session.did_open(session.server, session.documents[uri])
        self.before = {uri: session.documents[uri].text for uri in self.texts}
        for uri in self.texts.keys() - {*self.opened}:
            text = self.texts[uri]
            session.change(session.documents[uri], text, [{"text": text}])

    def __exit__(self, kind, error, trace):
        session = self.session
        if error is not None:
            return
        for uri in self.opened:
            session.close(session.documents[uri])
        for uri in self.texts.keys() - {*self.opened}:
            text = self.before[uri]
            session.change(session.documents[uri], text, [{"text": text}])


def run_seed(work):
    """種 1 つ分。誤りの文と、最も遅い要求と、確かめた数を返す。"""
    seed, server, directories = work
    with tempfile.TemporaryDirectory(prefix="bash-taso-lsp-fuzz-") as made:
        scratch = Path(made).resolve()
        if directories:
            source = directories[seed % len(directories)].resolve()
        else:
            fixtures = sorted(path for path in (ROOT / "tests/fixtures").iterdir() if path.is_dir())
            chosen = fixtures[seed % len(fixtures)]
            source = scratch / chosen.name
            shutil.copytree(chosen, source)
        session = None
        try:
            session = Session(seed, server, source, not directories, scratch)
            session.run()
            return seed, None, session.slowest, session.checked
        except Failure as failure:
            log = session.log if session else []
            lines = [f"種 {seed}（{source}）: {failure}", "直前の操作:", *log[:1], *log[-12:]]
            return seed, "\n  ".join(lines), (0, ""), Counter()
        finally:
            if session:
                session.kill()


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("directories", nargs="*", type=Path)
    parser.add_argument("--seed", type=int, default=random.randrange(1_000_000))
    parser.add_argument("--count", type=int, help="回数。なければ --seconds まで続ける")
    parser.add_argument("--seconds", type=float, default=50)
    parser.add_argument("--jobs", type=int, default=min(4, os.cpu_count() or 1), help="同時に動かす数")
    parser.add_argument("--server", default=default_server())
    parser.add_argument("--keep-going", action="store_true", help="誤りがあっても続ける")
    options = parser.parse_args()
    started, finished, failed, slowest = time.monotonic(), 0, 0, (0, "")
    checked = Counter()

    def seeds():
        seed = options.seed
        while (
            seed - options.seed < options.count
            if options.count
            else time.monotonic() - started < options.seconds
        ):
            yield seed, options.server, options.directories
            seed += 1

    waiting = seeds()
    # ほとんどは外部のコマンドを待つ時間なので、並べて動かす。
    with multiprocessing.get_context("spawn").Pool(options.jobs) as pool:
        running = [pool.apply_async(run_seed, (work,)) for _, work in zip(range(options.jobs), waiting)]
        while running:
            done = next((one for one in running if one.ready()), None)
            if done is None:
                running[0].wait(0.05)
                continue
            running.remove(done)
            _, failure, slow, counts = done.get()
            finished += 1
            slowest = max(slowest, slow)
            checked += counts
            if failure:
                failed += 1
                print(failure, flush=True)
            if not failed or options.keep_going:
                running += [pool.apply_async(run_seed, (work,)) for _, work in zip(range(1), waiting)]
    print(f"種 {options.seed} から {finished} 回、誤り {failed}、最も遅い要求 {slowest}")
    print("中身まで確かめた答え:", dict(sorted(checked.items())))
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
