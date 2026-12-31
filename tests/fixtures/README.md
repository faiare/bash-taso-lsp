# フィクスチャ

どれも、このリポジトリのために書いたもの。`tools/fuzz/fuzz.py` が写しを作り、でたらめに書き換えて使う。

- `deploy/`: 複数のファイルに分かれた、ありふれたスクリプト。`bin/` が `lib/` を `source` する。拡張子のないスクリプト、`.inc`、Bats の試験（`load`）を含む。
- `loop/`: `source` の輪、自分を読むもの、ないファイル、実行しないと決まらない行き先、ShellCheck のコメントで決まる行き先。
- `syntax/`: 書き方の見本。`kitchen_sink.sh` は多くの構文、`scopes.sh` は変数の見える範囲、`text.sh` は絵文字と結合文字、`crlf.sh` は CRLF の改行、`bash4.sh` は Bash 4 からの書き方、`broken.sh` は書きかけのコード、`functions.zsh` は zsh。

`deploy/`（Bats のほか）と `loop/`、`syntax/` の `kitchen_sink.sh`・`scopes.sh`・`text.sh` は、Bash 3.2 の `bash -n` で誤りにならない。
