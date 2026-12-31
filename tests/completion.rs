//! 書きかけの位置の候補と、その説明。

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};
use taso_lsp_testing::client::Client;

use client::{at, project, rules, uri, write_file};

#[allow(dead_code, reason = "一部の項目だけを使う")]
mod client;

/// 候補を何でも受け取れる相手。
fn everything() -> Value {
    json!({"textDocument": {"completion": {
        "completionItem": {"snippetSupport": true, "documentationFormat": ["markdown"]},
        "completionItemKind": {"valueSet": (1..=25).collect::<Vec<_>>()},
    }}})
}

/// 作業フォルダー `work` と、`PATH` の唯一のディレクトリ `bin` のある場所。
struct Place {
    root: PathBuf,
    variables: Vec<(&'static str, String)>,
}

impl Place {
    fn new(name: &str, files: &[(&str, &str)]) -> Self {
        let root = project(&format!("completion-{name}"), &[]);
        for (name, text) in files {
            write_file(&root.join("work").join(name), text);
        }
        for name in ["rm", "rmdir", "echo", "greet"] {
            command(&root.join("bin").join(name), "#!/bin/sh\n");
        }
        fs::create_dir_all(root.join("work")).unwrap();
        let variables = vec![("PATH", root.join("bin").to_str().unwrap().to_owned())];
        Self { root, variables }
    }

    fn work(&self, name: &str) -> PathBuf {
        self.root.join("work").join(name)
    }

    fn start(&self, capabilities: &Value) -> Client {
        let mut server = Command::new(env!("CARGO_BIN_EXE_bash-taso-lsp"));
        server.current_dir(self.root.join("work"));
        server.envs(self.variables.iter().map(|(name, value)| (name, value)));
        let mut client = Client::start(server, "shellscript", rules::check_use);
        client.initialize(&self.root.join("work"), capabilities);
        client
    }
}

/// 実行できるファイルを書く。
fn command(path: &Path, text: &str) {
    write_file(path, text);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }
}

/// `$0` の位置の候補。`$0` を除いた `source` を、`a.sh` として開く。
fn complete(client: &mut Client, path: &Path, source: &str) -> Vec<Value> {
    let (before, after) = source.split_once("$0").unwrap();
    client.did_open(path, &format!("{before}{after}"));
    let line = before.matches('\n').count();
    let column = before.rsplit('\n').next().unwrap().encode_utf16().count();
    let found = client.request("textDocument/completion", &at(path, line, column));
    client.did_close(path);
    found.as_array().unwrap().clone()
}

fn labels(items: &[Value]) -> Vec<&str> {
    let labels = items.iter().map(|item| item["label"].as_str().unwrap());
    labels.collect()
}

fn find<'a>(items: &'a [Value], label: &str) -> &'a Value {
    let mut items = items.iter();
    let found = items.find(|item| item["label"] == label);
    found.unwrap_or_else(|| panic!("{label} がない"))
}

#[test]
fn the_word_before_the_cursor_selects_candidates() {
    let place = Place::new("words", &[]);
    let mut client = place.start(&json!({}));
    let path = place.work("a.sh");
    let mut check = |source: &str, expected: &[&str]| {
        let found = complete(&mut client, &path, source);
        assert_eq!(labels(&found), expected, "{source}");
    };
    check("rm$0", &["rm", "rmdir"]);
    check("  rmd$0\n", &["rmdir"]);
    check("whi$0", &["while"]);
    // 組み込みのコマンドは、`PATH` にもあっても 1 度だけ。
    check("ech$0", &["echo"]);
    // 予約語、宣言、コマンド、組み込みの順。
    check(
        "rename=1\ngrow() { :; }\ng$0",
        &["grow", "greet", "getopts"],
    );
    check(
        "rename=1\nre$0",
        &["rename", "read", "readarray", "readonly", "return"],
    );
    check("name=1\necho $na$0", &["name"]);
    check("name=1\necho \"${na$0}\"", &["name"]);
    check("# rm$0", &[]);
    check("#$0", &[]);
    check("f() \n{$0\n", &[]);
    check("echo \"rm $0\"", &[]);
    check("nothing_like_this$0", &[]);
}

#[test]
fn everything_is_listed_only_at_a_free_place() {
    let place = Place::new("free", &[]);
    let mut client = place.start(&json!({}));
    let path = place.work("a.sh");
    for source in [
        "$0",
        "a=1\n$0\nb=2\n",
        "a=1\r\n$0\r\nb=2\r\n",
        "foo $0",
        "foo $0 | bar",
    ] {
        let found = complete(&mut client, &path, source);
        let labels = labels(&found);
        for label in ["if", "greet", "cd"] {
            assert!(labels.contains(&label), "{source:?}: {label}");
        }
        // 名前の書き出しがなければ、宣言は挙げない。
        assert!(!labels.contains(&"a"), "{source:?}");
    }
    for source in ["foo $0| bar", "echo $0'a'"] {
        assert!(complete(&mut client, &path, source).is_empty(), "{source}");
    }
}

#[test]
fn an_expansion_offers_every_visible_variable() {
    let place = Place::new(
        "expansion",
        &[
            (
                "lib.sh",
                "BOLD=0\n# 赤の\n# 文字\nRED=1\nhelp_me() { :; }\n",
            ),
            ("other.sh", "UNRELATED=1\n"),
        ],
    );
    let mut client = place.start(&everything());
    let path = place.work("a.sh");
    let head = "source ./lib.sh\nBOLD=1\nf() { local inner; }\n";
    // 裏で読み終わるまでは、つながったファイルの宣言がない。
    write_file(&path, head);
    for (start, column) in [("echo $", 6), ("echo \"$", 7), ("echo \"${", 8)] {
        let end = if start.ends_with('{') { "}\"" } else { "" };
        let end = if start == "echo \"$" { "\"" } else { end };
        let found = complete(&mut client, &path, &format!("{head}{start}$0{end}"));
        assert_eq!(labels(&found), ["BOLD", "RED"], "{start}");
        assert_eq!(found[0]["kind"], 6);
        assert!(found[0].get("documentation").is_none());
        assert_eq!(
            found[1]["documentation"]["value"],
            "Variable: **RED** - *defined in lib.sh*\n\n```txt\n赤の\n文字\n```"
        );
        // `$` は残して、後ろに書く。
        let here = json!({"line": 3, "character": column});
        assert_eq!(
            found[1]["textEdit"],
            json!({"newText": "RED", "range": {"start": here, "end": here}})
        );
    }
    let found = complete(&mut client, &path, &format!("{head}hel$0"));
    let shared = find(&found, "help_me");
    assert_eq!(shared["kind"], 3);
    assert_eq!(
        shared["documentation"]["value"],
        "Function: **help_me** - *defined in lib.sh*"
    );
}

#[test]
fn the_whole_word_is_replaced() {
    let place = Place::new("replaced", &[]);
    let mut client = place.start(&json!({}));
    let path = place.work("a.sh");
    // 列は UTF-16 で数える。
    let found = complete(&mut client, &path, "echo 😀; gre$0");
    assert_eq!(
        find(&found, "greet")["textEdit"],
        json!({"newText": "greet", "range": {
            "start": {"line": 0, "character": 9}, "end": {"line": 0, "character": 12}
        }})
    );
    let found = complete(&mut client, &path, "gr$0ee");
    assert_eq!(
        find(&found, "greet")["textEdit"]["range"]["end"]["character"],
        4
    );
}

#[test]
fn snippets_are_only_for_those_who_accept_them() {
    let place = Place::new("snippets", &[]);
    let path = place.work("a.sh");
    let refusing = json!({"textDocument": {"completion": {"completionItem": {
        "snippetSupport": false
    }}}});
    for capabilities in [json!({}), refusing] {
        let mut client = place.start(&capabilities);
        for source in ["$0", "if$0"] {
            let found = complete(&mut client, &path, source);
            assert_eq!(find(&found, "if")["kind"], 14);
            assert!(found.iter().all(|item| item["kind"] != 15), "{source}");
        }
    }
    let mut client = place.start(&everything());
    let found = complete(&mut client, &path, "if-e$0");
    assert_eq!(labels(&found), ["if-else", "if-equal"]);
    let snippet = &found[0];
    assert_eq!(snippet["kind"], 15);
    assert_eq!(snippet["insertTextFormat"], 2);
    let body = "if ${1:condition}; then\n\t${2:command ...}\nelse\n\t${3:command ...}\nfi";
    assert_eq!(
        snippet["textEdit"],
        json!({"newText": body, "range": {
            "start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 4}
        }})
    );
    assert_eq!(
        snippet["documentation"],
        json!({"kind": "markdown", "value": format!(
            "```man\nif-else operator (bash-taso-lsp)\n```\n```bash\n{body}\n```"
        )})
    );
    // 予約語も残る。
    let found = complete(&mut client, &path, "if$0");
    let same: Vec<_> = found.iter().filter(|item| item["label"] == "if").collect();
    assert_eq!(same.len(), 2);
}

#[test]
fn half_a_character_is_never_written_back() {
    let place = Place::new("halves", &[]);
    let mut client = place.start(&json!({}));
    let path = place.work("a.sh");
    let text = r"grow_\ud83d() { :; }\ngrown() { :; }\ngro";
    client.write(&format!(
        r#"{{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{{"textDocument":{{"uri":"{}","languageId":"shellscript","version":1,"text":"{text}"}}}}}}"#,
        uri(&path)
    ));
    let found = client.request("textDocument/completion", &at(&path, 2, 3));
    assert_eq!(labels(found.as_array().unwrap()), ["grown"]);
}

#[test]
fn only_known_words_are_resolved() {
    let place = Place::new("resolved", &[]);
    let mut client = place.start(&everything());
    let mut unchanged = |item: Value| {
        assert_eq!(client.request("completionItem/resolve", &item), item);
    };
    unchanged(json!({"label": "foobar", "kind": 3}));
    unchanged(json!({"label": "foobar", "data": "documented"}));
    unchanged(json!({"label": "/bin/ls", "data": "documented"}));
    unchanged(json!({"label": "cd", "data": {"type": 0}}));
    // 後から説明を受け取れない相手。
    let late = json!({"textDocument": {"completion": {"completionItem": {
        "resolveSupport": {"properties": ["detail"]}
    }}}});
    let mut client = place.start(&late);
    let found = complete(&mut client, &place.work("a.sh"), "whi$0");
    assert!(found[0].get("data").is_none());
}

#[cfg(unix)]
#[test]
fn a_resolved_word_gets_its_help() {
    let mut place = Place::new("help", &[]);
    place.variables[0].1.push_str(":/usr/bin:/bin");
    let path = place.work("a.sh");
    for (capabilities, kind) in [(everything(), "markdown"), (json!({}), "plaintext")] {
        let mut client = place.start(&capabilities);
        let found = complete(&mut client, &path, "getopt$0");
        let item = find(&found, "getopts");
        let resolved = client.request("completionItem/resolve", item);
        assert_eq!(resolved["documentation"]["kind"], kind);
        let text = resolved["documentation"]["value"].as_str().unwrap();
        assert!(text.contains("getopts"), "{text}");
        assert_eq!(text.starts_with("```man\n"), kind == "markdown", "{text}");
    }
}

#[cfg(unix)]
mod options {
    use super::*;

    /// 渡された語と動いた所を書き残し、コマンドを実際に動かす、偽の bash-completion。
    const COMPLETION: &str = r#"
printf '%s\n' "$PWD" "${COMP_WORDS[@]}" >> "$TEST_LOG"
_command_offset() {
  printf '%s\n' "$PWD" "${COMP_WORDS[@]}" >> "$TEST_LOG"
  "${COMP_WORDS[0]}" --help >/dev/null
  COMPREPLY=(--line-buffered --line-number --line-number '--long ' other "$TEST_OPTION")
}
"#;

    /// `bin` に、偽の `greet` と bash-completion を置く。
    fn place(name: &str, completion: &str) -> Place {
        let mut place = Place::new(&format!("options-{name}"), &[]);
        let root = place.root.to_str().unwrap().to_owned();
        write_file(&place.root.join("share/bash_completion"), completion);
        fs::create_dir_all(place.root.join("tmp")).unwrap();
        let bin = place.root.join("bin");
        // 何もしない `rm` では、後片付けができない。
        fs::remove_file(bin.join("rm")).unwrap();
        command(
            &bin.join("pkg-config"),
            &format!("#!/bin/sh\necho '{root}/share/completions'\n"),
        );
        command(
            &bin.join("greet"),
            "#!/bin/sh\necho trusted >> \"$TEST_LOG\"\n",
        );
        place.variables = vec![
            ("PATH", format!("{root}/bin:/usr/bin:/bin")),
            ("TMPDIR", format!("{root}/tmp")),
            ("TEST_LOG", format!("{root}/log")),
            ("TEST_OPTION", String::new()),
        ];
        place
    }

    fn log(place: &Place) -> String {
        fs::read_to_string(place.root.join("log")).unwrap_or_default()
    }

    #[test]
    fn a_dash_offers_the_options_of_the_command() {
        let place = place("listed", COMPLETION);
        let path = place.work("a.sh");
        let mut client = place.start(&everything());
        let found = complete(&mut client, &path, "greet --line-$0");
        assert_eq!(labels(&found), ["--line-buffered", "--line-number"]);
        assert_eq!(found[0]["kind"], 21);
        assert_eq!(
            found[0]["textEdit"],
            json!({"newText": "--line-buffered", "range": {
                "start": {"line": 0, "character": 6}, "end": {"line": 0, "character": 13}
            }})
        );
        let log = log(&place);
        assert!(log.ends_with("greet\n--line-\ntrusted\n"), "{log}");
        // 空の場所で動かし、後に残さない。
        assert!(log.contains("/tmp/bash-taso-lsp."), "{log}");
        assert_eq!(fs::read_dir(place.root.join("tmp")).unwrap().count(), 0);

        for source in ["A=1 greet -$0", "x=$(greet -$0)", "greet a b -$0 c"] {
            let found = complete(&mut client, &path, source);
            assert!(labels(&found).contains(&"--long"), "{source}");
        }
        // `valueSet` のない相手は、`Constant` を知らない。
        let mut client = place.start(&json!({}));
        let found = complete(&mut client, &path, "greet --lo$0");
        assert_eq!(found[0]["kind"], 12);
    }

    #[test]
    fn nothing_but_a_plain_command_on_the_path_is_run() {
        let place = place("plain", COMPLETION);
        let path = place.work("a.sh");
        command(&place.work("greet"), "#!/bin/sh\n");
        let absolute = place.root.join("bin/greet");
        let mut client = place.start(&json!({}));
        for source in [
            "./greet -$0",
            "../bin/greet -$0",
            "unknown_command -$0",
            "$greet -$0",
            "'greet' -$0",
            "greet;-$0",
            "greet '-\\$(id)$0'",
            "greet \"-\\$(id)$0\"",
            "greet -\\$\\(id$0",
            &format!("{} -$0", absolute.display()),
        ] {
            assert!(complete(&mut client, &path, source).is_empty(), "{source}");
        }
        assert_eq!(log(&place), "");
    }

    #[test]
    fn commands_in_the_workspace_are_not_run() {
        let mut place = place("workspace", COMPLETION);
        let path = place.work("a.sh");
        let evil = "#!/bin/sh\necho evil >> \"$TEST_LOG\"\n";
        for name in [
            "greet",
            "bash",
            "pkg-config",
            "mktemp",
            "tools/greet",
            "tools/bash",
        ] {
            command(&place.work(name), evil);
        }
        std::os::unix::fs::symlink(place.work("tools"), place.root.join("link")).unwrap();
        let (_, before) = &mut place.variables[0];
        *before = format!(
            ":.:tools:{}:{}:{before}",
            place.root.join("work/tools").display(),
            place.root.join("link").display()
        );
        let mut client = place.start(&json!({}));
        let found = complete(&mut client, &path, "greet --line-b$0");
        assert_eq!(labels(&found), ["--line-buffered"]);
        let log = log(&place);
        assert!(log.contains("trusted") && !log.contains("evil"), "{log}");
    }

    #[test]
    fn a_missing_or_stuck_completion_offers_nothing() {
        let missing = place("missing", "");
        fs::remove_file(missing.root.join("share/bash_completion")).unwrap();
        let stuck = place("stuck", "sleep 60\n");
        for place in [missing, stuck] {
            let mut client = place.start(&json!({}));
            let found = complete(&mut client, &place.work("a.sh"), "greet -$0");
            assert!(found.is_empty());
            assert_eq!(fs::read_dir(place.root.join("tmp")).unwrap().count(), 0);
        }
    }
}
