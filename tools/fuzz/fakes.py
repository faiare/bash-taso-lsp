"""`shellcheck` と `shfmt` の代わり。`fuzz.py` が、サーバーの `PATH` に置く。

    python3 -I fakes.py shellcheck|shfmt [引数]... < 文書

本物がなくても動き、答えが文書だけで決まるので、サーバーの返す位置と編集を、正確に確かめられる。
"""

import json
import re
import sys

# 誤りの数の上限。
MOST = 100
# 文書にこれがあれば、わけの分からないものを出して終わる。
CRASH = "# crash"


def indentation(options):
    """`textDocument/formatting` の設定の、`shfmt -i` の値。

    0 はタブになるので、空白を求める相手には、サーバーが 1 から 64 に収めて渡す。
    """
    return min(max(options["tabSize"], 1), 64) if options["insertSpaces"] else 0


def formatted(text, indent):
    """整形した `text`。整形できなければ `None`。"""
    if text.count("{") != text.count("}") or CRASH in text:
        return None
    lines = []
    for line in text.split("\n"):
        line = line.rstrip(" \t\r")
        body = line.lstrip("\t")
        if indent:
            line = " " * (indent * (len(line) - len(body))) + body
        if line or lines and lines[-1]:
            lines.append(line)
    text = "\n".join(lines).rstrip("\n")
    return text + "\n" if text else ""


def comments(text):
    """引用符のない `$name` と、使っていないように見える変数。

    `# shellcheck disable=` は、書いた行より後ろのすべてに効く。
    """
    found, disabled = [], set()
    for number, line in enumerate(text.split("\n"), 1):
        directive = re.match(r"[ \t]*#[ \t]*shellcheck[ \t].*?disable=([\w,]+)", line)
        if directive:
            disabled.update(directive[1].split(","))
        if re.match(r"[ \t]*#", line):
            continue

        def comment(code, level, match, message, fix=None):
            if f"SC{code}" not in disabled and len(found) < MOST:
                start, end = match.start(1) + 1, match.end(1) + 1
                place = {"line": number, "endLine": number, "column": start, "endColumn": end}
                found.append(
                    {"file": "-", **place, "level": level, "code": code, "message": message, "fix": fix}
                )

        unused = re.match(r"([a-z_]+)=", line)
        if unused:
            comment(2034, "warning", unused, f"{unused[1]} appears unused.")
        if re.search("[\"'`#\\\\]", line):
            continue
        for match in re.finditer(r"(?<=[ \t])(\$[A-Za-z_][A-Za-z_0-9]*)(?=[ \t]|\r?$)", line):
            quote = {"line": number, "endLine": number, "precedence": 1, "replacement": '"'}
            ends = [
                {"insertionPoint": point, "column": at + 1, "endColumn": at + 1}
                for point, at in [("afterEnd", match.end(1)), ("beforeStart", match.start(1))]
            ]
            fix = {"replacements": [{**quote, **end} for end in ends]}
            comment(2086, "info", match, f"Double quote {match[1]}.", fix)
    return found


def main():
    name, *arguments = sys.argv[1:]
    if "--version" in arguments or "-V" in arguments:
        print("version: 0.11.0" if name == "shellcheck" else "v3.12.0")
        return 0
    text = sys.stdin.buffer.read().decode("utf-8", "replace")
    if name == "shellcheck":
        if CRASH in text:
            print('{"comments": [')
            return 2
        found = comments(text)
        json.dump({"comments": found}, sys.stdout)
        return 1 if found else 0
    indents = [argument[3:] for argument in arguments if argument.startswith("-i=")]
    after = formatted(text, int(indents[-1]) if indents else 0)
    if after is None:
        print("<standard input>:1:1: not a valid program", file=sys.stderr)
        return 1
    sys.stdout.buffer.write(after.encode())
    return 0


if __name__ == "__main__":
    sys.exit(main())
