//! ShellCheck の起動と、診断の組み立て。
//!
//! 偽の ShellCheck（シェルスクリプト）で確かめるものは Unix だけで動く。名前が `real_` で始まるものは、
//! 本物が `PATH` にあるときだけ確かめる。

use std::ffi::OsStr;
use std::path::Path;
use std::sync::Arc;

use bash_taso_lsp::external::shellcheck::{Level, Request, read};
use bash_taso_lsp::folders::Folders;
use bash_taso_lsp::settings::Settings;
use serde_json::{Value, json};

use client::{Client, project, uri};

#[allow(dead_code, reason = "一部の項目だけを使う")]
mod client;

const ROOT: &str = if cfg!(windows) { "C:\\p" } else { "/p" };

/// 文書 `name` を調べるときの引数。
fn arguments(name: &str, source: &str, settings: &Settings) -> Option<Vec<String>> {
    let folders = Folders::new([ROOT]);
    let request = Request::new(Path::new(name), &Arc::from(source), settings, &folders)?;
    assert_eq!(request.program, *settings.shellcheck_path);
    let arguments = request.arguments.iter();
    Some(
        arguments
            .map(|argument| argument.to_str().unwrap().to_owned())
            .collect(),
    )
}

fn in_root(name: &str) -> String {
    Path::new(ROOT).join(name).to_str().unwrap().to_owned()
}

#[test]
fn the_arguments_follow_the_document_and_the_settings() {
    let mut settings = Settings::default();
    let file = in_root("bin/a.sh");
    let (root, directory) = (
        format!("--source-path={ROOT}"),
        format!("--source-path={}", in_root("bin")),
    );
    assert_eq!(
        arguments(&file, "echo", &settings).unwrap(),
        [
            "--shell=bash",
            "--format=json1",
            "--external-sources",
            &root,
            &directory,
            "-"
        ]
    );
    // 保存していない文書には、ディスクの場所がない。
    assert_eq!(
        arguments("\0untitled:a", "#!/bin/sh\n", &settings).unwrap(),
        ["--format=json1", "--external-sources", &root, "-"]
    );
    settings.shellcheck_external_sources = false;
    settings.shellcheck_arguments = ["-e", "SC2086"].map(Into::into).into();
    assert_eq!(
        arguments(&file, "#!/bin/sh\n", &settings).unwrap(),
        ["--format=json1", &root, &directory, "-e", "SC2086", "-"]
    );
    settings.shellcheck_path = String::new();
    assert_eq!(arguments(&file, "echo", &settings), None);
}

#[test]
fn the_dialect_is_given_only_when_nothing_else_tells_it() {
    let dialect = |name: &str, source: &str, written: &[&str]| {
        let settings = Settings {
            shellcheck_arguments: written.iter().copied().map(Into::into).collect(),
            ..Settings::default()
        };
        let found = arguments(&in_root(name), source, &settings)?;
        let shell = found.iter().find(|one| one.starts_with("--shell"));
        Some(shell.cloned().unwrap_or_default())
    };
    let some = |shell: &str| Some(shell.to_owned());
    assert_eq!(dialect("a.sh", "echo", &[]), some("--shell=bash"));
    // 書かれていれば、扱わないシェルでも ShellCheck に任せる。
    assert_eq!(dialect("a.sh", "#!/bin/zsh\n", &[]), some(""));
    assert_eq!(dialect("a.zsh", "# shellcheck shell=sh\n", &[]), some(""));
    assert_eq!(dialect("a.zsh", "echo", &[]), None);
    // 利用者の書いたものを優先する。
    assert_eq!(dialect("a.sh", "", &["--shell=ksh"]), some("--shell=ksh"));
    assert_eq!(dialect("a.sh", "", &["-s", "ksh"]), some(""));
    assert_eq!(dialect("a.sh", "", &["-sksh"]), some(""));
    assert_eq!(
        dialect("a.sh", "", &["--severity=error"]),
        some("--shell=bash")
    );
}

/// `line` 行の `column` から `end` までの指摘。どれも 1 から数える。
fn comment(code: u32, level: &str, (line, column, end): (u32, u32, u32)) -> Value {
    json!({
        "file": "-", "line": line, "endLine": line, "column": column, "endColumn": end,
        "level": level, "code": code, "message": format!("message {code}"), "fix": null,
    })
}

fn output(comments: &[Value]) -> String {
    json!({ "comments": comments }).to_string()
}

#[test]
fn columns_are_counted_in_characters() {
    let source = "\techo \"😀é\" $foo\r\nx\n";
    let found = |place| {
        let written = output(&[comment(2086, "info", place)]);
        read(written.as_bytes(), source).unwrap()[0].range
    };
    assert_eq!(found((1, 12, 16)).of(source), "$foo");
    assert_eq!(found((2, 1, 2)).of(source), "x");
    // 行からはみ出したものは、改行を含めずに丸める。
    assert_eq!(found((1, 12, 99)).of(source), "$foo");
    let end = u32::try_from(source.len()).unwrap();
    assert_eq!((found((9, 1, 2)).start, found((9, 1, 2)).end), (end, end));
    assert_eq!(found((0, 0, 0)).start, 0);
}

#[test]
fn unusual_output_is_read_as_far_as_possible() {
    let mut other = comment(2086, "info", (1, 1, 2));
    other["file"] = json!("./sourced.sh");
    let mut old = comment(1, "fatal", (1, 1, 2));
    old.as_object_mut().unwrap().remove("fix");
    let found = read(output(&[other, old]).as_bytes(), "echo").unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!((found[0].code, found[0].level), (1, Level::Error));
    assert!(found[0].fix.is_empty());
    for broken in ["", "[]", "Usage: shellcheck", "{\"comments\":[{}]}"] {
        assert!(read(broken.as_bytes(), "echo").is_err(), "{broken}");
    }
}

/// 1 行に多くの指摘があっても、時間が 2 乗にならない。
#[test]
fn a_long_line_with_many_findings_is_read_quickly() {
    let count = 100_000;
    let source = "é ".repeat(count);
    let places = (0..u32::try_from(count).unwrap()).map(|at| (1, at * 2 + 1, at * 2 + 2));
    let written: Vec<Value> = places.map(|place| comment(2086, "info", place)).collect();
    let written = output(&written);
    let start = std::time::Instant::now();
    let found = read(written.as_bytes(), &source).unwrap();
    assert!(found.iter().all(|found| found.range.of(&source) == "é"));
    assert!(start.elapsed().as_secs() < 10);
}

fn configure(client: &mut Client, settings: &Value) {
    let settings = json!({"settings": {"bashIde": settings}});
    client.notify("workspace/didChangeConfiguration", &settings);
}

fn diagnose(client: &mut Client, path: &Path) -> Vec<Value> {
    let document = json!({"textDocument": {"uri": uri(path)}});
    let report = client.request("textDocument/diagnostic", &document);
    assert_eq!(report["kind"], "full");
    report["items"].as_array().unwrap().clone()
}

#[test]
fn unresolved_sources_are_reported_when_asked() {
    let text = "source ./b.sh\nsource ./no.sh\n. $x\n# shellcheck source=/dev/null\n. $y\n";
    let root = project("diagnostics-sources", &[("a.sh", text), ("b.sh", "")]);
    let path = root.join("a.sh");
    let mut client = Client::open(&root, &json!({}));
    client.did_open(&path, text);
    configure(&mut client, &json!({"shellcheckPath": ""}));
    assert_eq!(diagnose(&mut client, &path), Vec::<Value>::new());
    let mut settings = json!({"shellcheckPath": "", "enableSourceErrorDiagnostics": true});
    configure(&mut client, &settings);
    let found = diagnose(&mut client, &path);
    let causes: Vec<(u64, &str)> = found
        .iter()
        .map(|one| {
            assert_eq!(one["severity"], 3);
            assert_eq!(one["source"], "bash-taso-lsp");
            assert!(one.get("code").is_none());
            let message = one["message"].as_str().unwrap();
            assert!(message.contains(":\n# shellcheck source=/my-file.sh #"));
            let line = one["range"]["start"]["line"].as_u64().unwrap();
            (line, message.lines().next().unwrap())
        })
        .collect();
    let expected = [
        (1, "failed to resolve path"),
        (2, "non-constant source not supported"),
    ];
    let expected = expected.map(|(line, cause)| {
        (
            line,
            format!("Source command could not be analyzed: {cause}."),
        )
    });
    let expected: Vec<_> = expected
        .iter()
        .map(|(line, text)| (*line, &**text))
        .collect();
    assert_eq!(causes, expected);
    settings["includeAllWorkspaceSymbols"] = json!(true);
    configure(&mut client, &settings);
    assert_eq!(diagnose(&mut client, &path), Vec::<Value>::new());
}

/// ShellCheck がなくても、ほかの機能は動き、記録は 1 度だけ。
#[test]
fn a_missing_shellcheck_is_logged_once() {
    let text = "f() { :; }\nf\n";
    let root = project("diagnostics-missing", &[("a.sh", text)]);
    let path = root.join("a.sh");
    let mut client = Client::open(&root, &json!({}));
    client.did_open(&path, text);
    configure(
        &mut client,
        &json!({"shellcheckPath": "no-such-shellcheck"}),
    );
    for _ in 0..2 {
        assert_eq!(diagnose(&mut client, &path), Vec::<Value>::new());
        client.did_change(&path, &json!([{"text": format!("{text}\n")}]));
    }
    assert_eq!(diagnose(&mut client, &path), Vec::<Value>::new());
    let log = client.finish();
    assert_eq!(log.matches("no executable was found").count(), 1, "{log}");
}

fn has_shellcheck() -> bool {
    let found = std::process::Command::new(OsStr::new("shellcheck"))
        .arg("--version")
        .output();
    if found.is_err() {
        eprintln!("shellcheck がないので、確かめない");
    }
    found.is_ok()
}

#[test]
fn real_findings_are_reported() {
    if !has_shellcheck() {
        return;
    }
    let text = "#!/bin/bash\necho \"😀\" $foo\nunused=1\n";
    let root = project("diagnostics-real", &[("a.sh", text)]);
    let path = root.join("a.sh");
    let mut client = Client::open(&root, &json!({}));
    client.did_open(&path, text);
    configure(&mut client, &json!({"shellcheckArguments": "--norc"}));
    let found = diagnose(&mut client, &path);
    let mut codes: Vec<&str> = found
        .iter()
        .map(|one| one["code"].as_str().unwrap())
        .collect();
    codes.sort_unstable();
    assert_eq!(codes, ["SC2034", "SC2086", "SC2154"], "{found:?}");
    let quoted = found.iter().find(|one| one["code"] == "SC2086").unwrap();
    // `😀` は、UTF-16 では 2 つ。
    assert_eq!(
        quoted["range"],
        json!({"start": {"line": 1, "character": 10}, "end": {"line": 1, "character": 14}})
    );
}

/// `source` するファイルを、文書のディレクトリと、作業フォルダーから探す。
#[test]
fn real_sources_are_followed() {
    if !has_shellcheck() {
        return;
    }
    let text = "#!/bin/bash\nsource near.sh\nsource lib/far.sh\necho \"$near$far\"\n";
    let files = [
        ("bin/a.sh", text),
        ("bin/near.sh", "near=1\n"),
        ("lib/far.sh", "far=1\n"),
    ];
    let root = project("diagnostics-followed", &files);
    let path = root.join("bin/a.sh");
    let mut client = Client::open(&root, &json!({}));
    client.did_open(&path, text);
    configure(&mut client, &json!({"shellcheckArguments": ["--norc"]}));
    assert_eq!(diagnose(&mut client, &path), Vec::<Value>::new());
    // 行き先が変われば、調べ直す。
    let far = root.join("lib/far.sh");
    client::write_file(&far, "other=1\n");
    client.file_changed(&far, 2);
    let found = diagnose(&mut client, &path);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0]["code"], "SC2154");
}

/// 文書のあるディレクトリから上の `.shellcheckrc` に従う。
#[test]
fn real_settings_near_the_document_are_used() {
    if !has_shellcheck() {
        return;
    }
    let text = "#!/bin/bash\necho $foo\n";
    let files = [
        ("sub/a.sh", text),
        ("sub/.shellcheckrc", "disable=SC2086,SC2154\n"),
    ];
    let root = project("diagnostics-rc", &files);
    let path = root.join("sub/a.sh");
    let mut client = Client::open(&root, &json!({}));
    client.did_open(&path, text);
    assert_eq!(diagnose(&mut client, &path), Vec::<Value>::new());
}

#[cfg(unix)]
mod fake {
    use std::fs;
    use std::os::unix::fs::PermissionsExt as _;
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    use super::*;

    /// 起動するたびに `runs` に 1 行足し、`output` を返す。入力に `hold` があれば、終わらない。
    const SCRIPT: &str = r#"#!/bin/sh
cd "$(dirname "$0")" || exit
echo $$ > process
printf '%s\n' "$*" >> runs
cat > input
if grep -q hold input; then sleep 60; fi
cat errors >&2
cat output
exit 1
"#;

    struct Fake {
        client: Client,
        path: PathBuf,
        directory: PathBuf,
    }

    impl Fake {
        fn open(name: &str, text: &str, output: &str, capabilities: &Value) -> Self {
            let files = [
                ("a.sh", text),
                ("fake/shellcheck", SCRIPT),
                ("fake/output", output),
                ("fake/errors", ""),
                ("fake/runs", ""),
            ];
            let root = project(name, &files);
            let directory = root.join("fake");
            let program = directory.join("shellcheck");
            fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
            let mut client = Client::open(&root, capabilities);
            configure(&mut client, &json!({"shellcheckPath": program}));
            let path = root.join("a.sh");
            client.did_open(&path, text);
            Self {
                client,
                path,
                directory,
            }
        }

        fn diagnose(&mut self) -> Vec<Value> {
            diagnose(&mut self.client, &self.path)
        }

        fn change(&mut self, text: &str) {
            self.client.did_change(&self.path, &json!([{"text": text}]));
        }

        fn runs(&self) -> usize {
            let runs = fs::read_to_string(self.directory.join("runs")).unwrap();
            runs.lines().count()
        }

        fn wait_for_runs(&self, count: usize) {
            let start = Instant::now();
            while self.runs() < count {
                assert!(start.elapsed().as_secs() < 30, "起動しない");
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }

    #[test]
    fn findings_carry_what_the_client_declared() {
        let written = output(&[
            comment(2034, "warning", (1, 1, 2)),
            comment(1000, "error", (1, 1, 2)),
            comment(2086, "info", (2, 1, 2)),
            comment(2006, "style", (2, 1, 2)),
        ]);
        let own = json!({"codeDescriptionSupport": true, "tagSupport": {"valueSet": [1]}});
        for (name, declared, is_accepted) in [
            ("diagnostics-plain", json!({}), false),
            (
                "diagnostics-pull",
                json!({"textDocument": {"diagnostic": own}}),
                true,
            ),
            // 3.17 の相手は、こちらに宣言する。
            (
                "diagnostics-push",
                json!({"textDocument": {"publishDiagnostics": own}}),
                true,
            ),
        ] {
            let mut fake = Fake::open(name, "a=1\nb\n", &written, &declared);
            let found = fake.diagnose();
            let severities: Vec<&Value> = found.iter().map(|one| &one["severity"]).collect();
            assert_eq!(severities, [2, 1, 3, 4]);
            let unused = &found[0];
            assert_eq!(unused["code"], "SC2034");
            assert_eq!(unused["source"], "shellcheck");
            assert_eq!(unused["message"], "message 2034");
            if is_accepted {
                assert_eq!(unused["tags"], json!([1]));
                let href = &unused["codeDescription"]["href"];
                assert_eq!(href, "https://www.shellcheck.net/wiki/SC2034");
            } else {
                assert!(unused.get("tags").is_none());
                assert!(unused.get("codeDescription").is_none());
            }
            assert!(found[1].get("tags").is_none());
        }
    }

    #[test]
    fn the_same_content_is_checked_once() {
        let written = output(&[comment(2086, "info", (1, 1, 2))]);
        let kinds = json!({"codeActionKind": {"valueSet": ["quickfix"]}});
        let declared = json!({"textDocument": {"codeAction": {"codeActionLiteralSupport": kinds}}});
        let mut fake = Fake::open("diagnostics-once", "a=1\n", &written, &declared);
        // 答えを待たずに、両方を尋ねる。
        let document = json!({"uri": uri(&fake.path)});
        let start = json!({"line": 0, "character": 0});
        let asked = json!({
            "textDocument": document,
            "range": {"start": start, "end": start},
            "context": {"diagnostics": []},
        });
        let diagnostics = json!({"textDocument": document});
        let diagnostics = fake.client.send("textDocument/diagnostic", &diagnostics);
        let actions = fake.client.send("textDocument/codeAction", &asked);
        let found = fake.client.response(actions);
        assert_eq!(found["result"].as_array().unwrap().len(), 1, "{found}");
        let found = fake.client.response(diagnostics);
        assert_eq!(found["result"]["items"].as_array().unwrap().len(), 1);
        assert_eq!(fake.runs(), 1);
        let input = fs::read_to_string(fake.directory.join("input")).unwrap();
        assert_eq!(input, "a=1\n");

        // 自分を保存しただけでは、調べ直さない。
        let document = json!({"textDocument": {"uri": uri(&fake.path)}});
        fake.client.notify("textDocument/didSave", &document);
        assert_eq!(fake.diagnose().len(), 1);
        assert_eq!(fake.runs(), 1);
        // ほかのファイルが変われば、`source` するファイルも変わったかもしれない。
        let other = fake.path.with_file_name("other.sh");
        fake.client.file_changed(&other, 2);
        assert_eq!(fake.diagnose().len(), 1);
        assert_eq!(fake.runs(), 2);
        let program = fake.directory.join("shellcheck");
        let settings = json!({"shellcheckPath": program, "shellcheckArguments": "-e SC1000"});
        configure(&mut fake.client, &settings);
        assert_eq!(fake.diagnose().len(), 1);
        let runs = fs::read_to_string(fake.directory.join("runs")).unwrap();
        assert!(runs.ends_with(" -e SC1000 -\n"), "{runs}");
        assert_eq!(fake.runs(), 3);
    }

    #[test]
    fn repeated_edits_are_checked_once_after_a_pause() {
        let mut fake = Fake::open("diagnostics-pause", "a=0\n", &output(&[]), &json!({}));
        fake.diagnose();
        assert_eq!(fake.runs(), 1);
        let document = json!({"textDocument": {"uri": uri(&fake.path)}});
        let start = Instant::now();
        let ids: Vec<i64> = (1..=10)
            .map(|number| {
                fake.change(&format!("a={number}\n"));
                fake.client.send("textDocument/diagnostic", &document)
            })
            .collect();
        for id in ids {
            assert!(fake.client.response(id).get("result").is_some());
        }
        assert!(start.elapsed() >= Duration::from_millis(500));
        let input = fs::read_to_string(fake.directory.join("input")).unwrap();
        assert_eq!(input, "a=10\n");
        // 機械が重いと、編集の間が空くことがある。
        assert!((2..=3).contains(&fake.runs()), "{}", fake.runs());
    }

    #[test]
    fn an_edit_stops_the_running_check() {
        let mut fake = Fake::open("diagnostics-stop", "hold\n", &output(&[]), &json!({}));
        let document = json!({"textDocument": {"uri": uri(&fake.path)}});
        let id = fake.client.send("textDocument/diagnostic", &document);
        fake.wait_for_runs(1);
        let start = Instant::now();
        fake.change("a=1\n");
        assert_eq!(fake.client.response(id)["result"]["items"], json!([]));
        assert!(start.elapsed().as_secs() < 8, "止まるのを待った");
        assert_eq!(fake.runs(), 2);
    }

    #[test]
    fn running_commands_are_stopped_before_the_end() {
        let mut fake = Fake::open("diagnostics-end", "hold\n", &output(&[]), &json!({}));
        let document = json!({"textDocument": {"uri": uri(&fake.path)}});
        fake.client.send("textDocument/diagnostic", &document);
        fake.wait_for_runs(1);
        fake.client.notify("exit", &Value::Null);
        fake.client.exit_code();
        let process = fs::read_to_string(fake.directory.join("process")).unwrap();
        let found = std::process::Command::new("ps")
            .args(["-p", process.trim()])
            .output()
            .unwrap();
        assert!(!found.status.success(), "残っている: {process}");
    }

    #[test]
    fn an_unusable_shellcheck_is_logged_once() {
        // `json1` のない版。
        let mut fake = Fake::open("diagnostics-old", "a=1\n", "", &json!({}));
        fs::write(fake.directory.join("errors"), "Unknown format json1\n").unwrap();
        assert_eq!(fake.diagnose(), Vec::<Value>::new());
        assert_eq!(fake.diagnose(), Vec::<Value>::new());
        assert_eq!(fake.runs(), 1);
        fake.change("a=2\n");
        assert_eq!(fake.diagnose(), Vec::<Value>::new());
        assert_eq!(fake.runs(), 2);
        // 次に使えれば、使う。
        let written = output(&[comment(2086, "info", (1, 1, 2))]);
        fs::write(fake.directory.join("output"), written).unwrap();
        fake.change("a=3\n");
        assert_eq!(fake.diagnose().len(), 1);
        let log = fake.client.finish();
        assert_eq!(log.matches("cannot read the output").count(), 1, "{log}");
        assert!(log.contains("Unknown format json1"), "{log}");
    }
}
