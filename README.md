# bash-taso-lsp

A language server for Bash, written in Rust. It speaks the
[Language Server Protocol](https://microsoft.github.io/language-server-protocol/) 3.18 over
standard input and output, and does not need Node.js.

It is developed as the Bash language server of Taso Code, an IDE. It contains no Taso Code-specific
extensions to the protocol, so other LSP clients can use it too. Its behaviour and settings are ported
from [bash-language-server](https://github.com/bash-lsp/bash-language-server).

## Features

- Completion of variables, functions, commands, options, reserved words and snippets
- Hover with the documentation of commands, and optionally explainshell
- Go to definition, references, highlights and rename, across files connected by `source`
- Document and workspace symbols
- Diagnostics and quick fixes from [ShellCheck](https://github.com/koalaman/shellcheck)
- Formatting with [shfmt](https://github.com/mvdan/sh)

ShellCheck and shfmt are not included. The server runs them when they are on the `PATH`; without them,
the other features keep working.

## Settings

The server asks for the `bashIde` section with `workspace/configuration`. The same object can be given as
`initializationOptions`. Items that are not written have their default values.

| Item | Default | Environment variable |
|---|---|---|
| `backgroundAnalysisMaxFiles` | `500` | `BACKGROUND_ANALYSIS_MAX_FILES` |
| `backgroundAnalysisIgnore` | `["**/node_modules/**", "**/.git/**"]` | |
| `enableSourceErrorDiagnostics` | `false` | `ENABLE_SOURCE_ERROR_DIAGNOSTICS` |
| `explainshellEndpoint` | `""` | `EXPLAINSHELL_ENDPOINT` |
| `globPattern` | `"**/*@(.sh\|.inc\|.bash\|.command)"` | `GLOB_PATTERN` |
| `includeAllWorkspaceSymbols` | `false` | `INCLUDE_ALL_WORKSPACE_SYMBOLS` |
| `logLevel` | `"info"` | `BASH_IDE_LOG_LEVEL` |
| `shellcheckArguments` | `[]` | `SHELLCHECK_ARGUMENTS` |
| `shellcheckExternalSources` | `true` | `SHELLCHECK_EXTERNAL_SOURCES` |
| `shellcheckPath` | `"shellcheck"` | `SHELLCHECK_PATH` |
| `shfmt.path` | `"shfmt"` | `SHFMT_PATH` |
| `shfmt.additionalArguments` | `[]` | |
| `shfmt.ignoreEditorconfig` | `false` | `SHFMT_IGNORE_EDITORCONFIG` |
| `shfmt.languageDialect` | `"auto"` | `SHFMT_LANGUAGE_DIALECT` |
| `shfmt.binaryNextLine` | `false` | `SHFMT_BINARY_NEXT_LINE` |
| `shfmt.caseIndent` | `false` | `SHFMT_CASE_INDENT` |
| `shfmt.funcNextLine` | `false` | `SHFMT_FUNC_NEXT_LINE` |
| `shfmt.keepPadding` | `false` | `SHFMT_KEEP_PADDING` |
| `shfmt.simplifyCode` | `false` | `SHFMT_SIMPLIFY_CODE` |
| `shfmt.spaceRedirects` | `false` | `SHFMT_SPACE_REDIRECTS` |

An empty `shellcheckPath` or `shfmt.path` turns the program off. The server uses the network only when
`explainshellEndpoint` is set; it then sends the hovered command to that server. Redirects are not followed, so
set the final address.

Files that are larger than 8 MiB or have more than 3000 pipes (`|`) are not parsed, so features that depend on
the syntax return nothing for them.

## Installation

Download an archive from the [releases](https://github.com/faiare/bash-taso-lsp/releases).

| Archive | Platform |
|---|---|
| `aarch64-apple-darwin` | macOS 11.0 or later (Apple silicon) |
| `x86_64-apple-darwin` | macOS 11.0 or later (Intel) |
| `aarch64-unknown-linux-gnu` | Linux with glibc 2.34 or later (arm64) |
| `x86_64-unknown-linux-gnu` | Linux with glibc 2.34 or later (x86_64) |

There are no Windows builds. The macOS executables are not notarized by Apple.

To check a download, put `SHA256SUMS` next to it. The second command uses the GitHub CLI to verify
that the archive was built by this repository's GitHub Actions workflow.

```sh
shasum -a 256 --ignore-missing -c SHA256SUMS
gh attestation verify bash-taso-lsp-*.tar.gz --repo faiare/bash-taso-lsp
```

Then unpack it, put `bash-taso-lsp` in a directory on your `PATH`, and start it without arguments or with
`start`.

### Building from source

Rust 1.100 or later and a C compiler are required.

```sh
git clone https://github.com/faiare/bash-taso-lsp
cd bash-taso-lsp
cargo build --locked --profile dist
```

The executable is `target/dist/bash-taso-lsp`.

## Development

```sh
cargo test
cargo clippy --all-targets -- -D warnings
```

The server tests check every message against the official LSP 3.18 meta model. `tools/fuzz/fuzz.py` drives
the server with random edits and requests. `tools/oracle` compares the answers with those of
bash-language-server.

## License

[MIT](LICENSE). Much of the behaviour is ported from
[bash-language-server](https://github.com/bash-lsp/bash-language-server) (MIT, Copyright (c) 2018 Mads
Hartmann). Its license, and those of the other included software, are in
[`THIRD_PARTY_LICENSES`](THIRD_PARTY_LICENSES) and [`RUST_LICENSES`](RUST_LICENSES).
