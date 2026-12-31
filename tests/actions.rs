//! ShellCheck の直し方と、知らせないようにするコメント。

use std::io::Write as _;
use std::process::{Command, Stdio};
use std::sync::atomic::AtomicBool;

use bash_taso_lsp::actions::{Action, Added, add_disabled_rule, find};
use bash_taso_lsp::external::shellcheck::{Finding, Level, Replacement, read};
use bash_taso_lsp::syntax::Tree;
use bash_taso_lsp::text::TextRange;
use serde_json::{Value, json};

use client::{Client, project, uri};

#[allow(dead_code, reason = "一部の項目だけを使う")]
mod client;

fn finding(range: TextRange, code: u32) -> Finding {
    Finding {
        range,
        level: Level::Warning,
        code,
        message: String::new(),
        fix: Vec::new(),
    }
}

/// `text` の中の、初めの `needle`。
fn range_of(text: &str, needle: &str) -> TextRange {
    TextRange::at(text.find(needle).unwrap(), needle.len())
}

fn actions(text: &str, findings: &[Finding], range: TextRange) -> Vec<Action> {
    find(&Tree::parse(text), findings, range, &AtomicBool::new(false))
}

/// `needle` にある、規則 `code` の指摘への提案。
fn suppressions(text: &str, needle: &str, code: u32) -> Vec<Action> {
    let range = range_of(text, needle);
    actions(text, &[finding(range, code)], range)
}

fn apply(text: &str, action: &Action) -> String {
    let mut edited = text.to_owned();
    for edit in action.edits.iter().rev() {
        let range = edit.range.start as usize..edit.range.end as usize;
        edited.replace_range(range, &edit.text);
    }
    edited
}

fn titles(actions: &[Action]) -> Vec<&str> {
    actions.iter().map(|action| &*action.title).collect()
}

const FOR_COMMAND: &str = "Disable ShellCheck rule SC2154 for this command";
const FOR_FILE: &str = "Disable ShellCheck rule SC2154 for the entire file";

/// 本物が `text` に見つけたこと。なければ `None`。
fn lint(text: &str) -> Option<Vec<Finding>> {
    let mut process = Command::new("shellcheck")
        .args(["--norc", "--shell=bash", "--format=json1", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .ok()?;
    let mut input = process.stdin.take().unwrap();
    input.write_all(text.as_bytes()).unwrap();
    drop(input);
    let output = process.wait_with_output().unwrap().stdout;
    Some(read(&output, text).unwrap())
}

/// 直した `text` を本物で調べ、規則 `code` の指摘だけの文を返す。構文は壊れていないこと。
fn left(text: &str, code: u32) -> Option<Vec<String>> {
    assert!(!Tree::parse(text).root().has_error(), "{text}");
    let found = lint(text)?;
    assert!(
        found.iter().all(|one| one.level != Level::Error),
        "{text}\n{found:?}"
    );
    let found = found.into_iter().filter(|one| one.code == code);
    Some(found.map(|one| one.message).collect())
}

#[test]
fn a_rule_is_disabled_for_one_command() {
    for (source, expected) in [
        ("echo \"$foo\"", "# D\necho \"$foo\""),
        (
            "if true; then\n\t echo \"$foo\"\nfi",
            "\t # D\n\t echo \"$foo\"",
        ),
        ("echo \\\n  \"$foo\"", "# D\necho \\\n  \"$foo\""),
        ("A=1 \\\nB=\"$foo\" env", "# D\nA=1"),
        ("echo hello |\n  cat \"$foo\"", "# D\necho hello |"),
        ("true &&\n  echo \"$foo\"", "# D\ntrue &&"),
        ("echo hello > \\\n  \"$foo\"", "# D\necho hello >"),
        ("echo \"hello\n$foo\"", "# D\necho \"hello"),
        ("cat <<EOF\n$foo\nEOF", "# D\ncat <<EOF"),
        (
            "value=$(\n  echo \"$foo\"\n)\necho \"$value\"",
            "  # D\n  echo \"$foo\"",
        ),
        ("if [ \"$foo\" = yes ]; then :; fi", "# D\nif ["),
        (
            "if false; then :; elif [ \"$foo\" = yes ]; then :; fi",
            "# D\nif false;",
        ),
        (
            "if false; then :; else\n  echo \"$foo\"\nfi",
            "  # D\n  echo \"$foo\"",
        ),
        (
            "while true; do\n  echo \"$foo\"\ndone",
            "  # D\n  echo \"$foo\"",
        ),
        ("case x in\n  \"$foo\") :;;\nesac", "# D\ncase x in"),
        (
            "case x in\n  x)\n    echo \"$foo\";;\nesac",
            "    # D\n    echo \"$foo\"",
        ),
        ("f() { echo \"$foo\"; }", "# D\nf()"),
        ("f() {\n  :; echo \"$foo\"\n}", "# D\nf()"),
        (
            "echo \"# shellcheck disable=SC2000\"\necho \"$foo\"",
            "# D\necho \"$foo\"",
        ),
    ] {
        let text = format!("#!/bin/bash\n: before\n{source}\necho \"$bar\"\n");
        let found = suppressions(&text, "$foo", 2154);
        assert_eq!(titles(&found), [FOR_COMMAND, FOR_FILE], "{source}");
        assert!(found.iter().all(|action| !action.is_fix));
        let one = apply(&text, &found[0]);
        let expected = expected.replace("# D", "# shellcheck disable=SC2154");
        assert!(one.contains(&expected), "{one}");
        // ほかの命令の指摘は残る。
        if let Some(left) = left(&one, 2154) {
            assert_eq!(left, ["bar is referenced but not assigned."], "{one}");
        }
        let file = apply(&text, &found[1]);
        assert!(file.starts_with("#!/bin/bash\n# shellcheck disable=SC2154\n: before\n"));
        assert_eq!(left(&file, 2154).unwrap_or_default(), [""; 0], "{file}");
    }
}

#[test]
fn comments_are_put_only_where_they_affect_nothing_else() {
    // 配列の中でなく、代入の上。
    let text = "#!/bin/bash\n: before\nitems=(\n  $foo\n)\nother=( $bar )";
    let found = suppressions(text, "$foo", 2206);
    assert!(apply(text, &found[0]).contains("# shellcheck disable=SC2206\nitems=("));
    // 初めの命令の上に書くと、ファイル全体に効く。
    for header in ["", "#!/bin/bash\n", "#!/bin/bash\n\n# License\n\n"] {
        let text = format!("{header}echo \"$foo\"\necho \"$bar\"");
        assert_eq!(titles(&suppressions(&text, "$foo", 2154)), [FOR_FILE]);
    }
    let text = "#!/bin/bash\nf() {\n  echo \"$foo\"\n}\n";
    let found = suppressions(text, "$foo", 2154);
    assert!(apply(text, &found[0]).contains("  # shellcheck disable=SC2154\n  echo"));
    // 同じ行に、ほかの命令がある。
    let text = "#!/bin/bash\n: before\n:; echo \"$foo\"";
    assert_eq!(titles(&suppressions(text, "$foo", 2154)), [FOR_FILE]);
}

#[test]
fn directives_are_extended_in_their_scope() {
    let text = "#!/bin/bash\n# License\n# shellcheck disable=SC1000-SC1002\n: before\n  # shellcheck disable=2000,SC3000 # reason\n  # another comment\n  echo \"$foo\"\necho \"$bar\"";
    let found = suppressions(text, "$foo", 2154);
    let one = apply(text, &found[0]);
    assert!(one.contains("  # shellcheck disable=2000,SC2154,SC3000 # reason\n  # another"));
    assert!(one.contains("# shellcheck disable=SC1000-SC1002\n"));
    let file = apply(text, &found[1]);
    assert!(file.contains("# shellcheck disable=SC1000-SC1002,SC2154\n"));
    assert!(file.contains("# shellcheck disable=2000,SC3000 # reason"));
    // もう無効なものには、何も提案しない。
    let text = "# shellcheck disable=all\n: before\n# shellcheck disable=SC2154\necho \"$foo\"";
    assert_eq!(suppressions(text, "$foo", 2154), []);
    // 行の後ろのコメントは、書き換えない。
    let text = ": before\n: b # shellcheck disable=SC1000\necho \"$foo\"";
    let one = apply(text, &suppressions(text, "$foo", 2154)[0]);
    assert!(one.contains("disable=SC1000\n# shellcheck disable=SC2154\necho"));
}

#[test]
fn line_ends_are_kept() {
    let text = "#!/bin/bash\r\n: before\r\n\techo \"$foo\"";
    let found = suppressions(text, "$foo", 2154);
    let expected = "#!/bin/bash\r\n: before\r\n\t# shellcheck disable=SC2154\r\n\techo \"$foo\"";
    assert_eq!(apply(text, &found[0]), expected);
    let expected = "#!/bin/bash\r\n# shellcheck disable=SC2154\r\n: before\r\n\techo \"$foo\"";
    assert_eq!(apply(text, &found[1]), expected);
    // シバンだけで、改行がない。
    let text = "#!/bin/unsupported";
    let found = suppressions(text, text, 1071);
    assert_eq!(found.len(), 1);
    let expected = "#!/bin/unsupported\n# shellcheck disable=SC1071\n";
    assert_eq!(apply(text, &found[0]), expected);
}

#[test]
fn rules_are_added_to_a_directive() {
    let added = |line: &str, code| match add_disabled_rule(line, code) {
        Added::Extended(range, rules) => {
            let (before, after) = line.split_at(range.start as usize);
            Some(format!("{before}{rules}{}", &after[range.of(line).len()..]))
        }
        Added::Covered => Some(line.to_owned()),
        Added::Unlisted => None,
    };
    for (line, expected) in [
        (
            "# shellcheck disable=SC3000,SC1000",
            "# shellcheck disable=SC1000,SC2154,SC3000",
        ),
        (
            "\t#shellcheck\tdisable=2000,3000 # reason",
            "\t#shellcheck\tdisable=2000,SC2154,3000 # reason",
        ),
        (
            "# shellcheck disable=SC1000-SC1002 source=/dev/null",
            "# shellcheck disable=SC1000-SC1002,SC2154 source=/dev/null",
        ),
        (
            "# shellcheck source=\"path # disable=SC1000\" disable=SC2000",
            "# shellcheck source=\"path # disable=SC1000\" disable=SC2000,SC2154",
        ),
        (
            "# shellcheck source='path disable=SC1000' disable=SC2000",
            "# shellcheck source='path disable=SC1000' disable=SC2000,SC2154",
        ),
        // 閉じていない引用符は、本家の正規表現と同じく読み飛ばす。
        (
            "# shellcheck source=\"é disable=SC2000",
            "# shellcheck source=\"é disable=SC2000,SC2154",
        ),
    ] {
        assert_eq!(added(line, 2154).as_deref(), Some(expected));
    }
    for (rules, code, expected) in [
        ("SC1000-SC9999", 1000, "SC1000-SC9999"),
        ("SC1000-SC9999", 9999, "SC1000-SC9999"),
        ("SC2154-SC2154", 2154, "SC2154-SC2154"),
        ("SC2000-SC3000", 1999, "SC1999,SC2000-SC3000"),
        ("SC2000-SC3000", 3001, "SC2000-SC3000,SC3001"),
        ("SC3000-SC2000", 2154, "SC2154,SC3000-SC2000"),
        ("0999-SC1001", 1000, "0999-SC1001"),
        ("0000-0002", 1, "0000-0002"),
        ("2154", 2154, "2154"),
        ("all", 2154, "all"),
    ] {
        let line = format!("# shellcheck disable={rules}");
        let expected = format!("# shellcheck disable={expected}");
        assert_eq!(added(&line, code), Some(expected));
    }
    for line in [
        "# ordinary comment",
        "# shellcheck",
        "# shellcheckdisable=SC1000",
        "# shellcheck source=/dev/null # disable=SC1000",
        "# shellcheck source=\"disable=SC1000\"",
        "# shellcheck disable=\"SC1000\"",
        "# shellcheck disable=SC1000 \\",
        "# shellcheck disable=1000-999999999999",
        "# shellcheck disable=invalid",
        "# shellcheck disable=",
    ] {
        assert_eq!(added(line, 2154), None, "{line}");
    }
}

fn replacement(range: (u32, u32), text: &str, precedence: i64, is_before: bool) -> Replacement {
    Replacement {
        range: TextRange::new(range.0, range.1),
        text: text.into(),
        precedence,
        is_before,
    }
}

#[test]
fn replacements_are_applied_in_the_order_of_shellcheck() {
    let text = "echo $foo";
    let whole = TextRange::new(5, 9);
    let fixed = |fix: Vec<Replacement>| {
        let mut finding = finding(whole, 2086);
        finding.fix = fix;
        let found = actions(text, &[finding], whole);
        let action = found.iter().find(|action| action.is_fix)?;
        assert_eq!(action.title, "Apply fix for SC2086");
        assert_eq!(action.fixes, [whole]);
        // 仕様では、同じ位置に入れるものは、並べた順になる。
        let mut edited = String::new();
        let mut from = 0;
        for edit in &action.edits {
            edited.push_str(&text[from..edit.range.start as usize]);
            edited.push_str(&edit.text);
            from = edit.range.end as usize;
        }
        edited.push_str(&text[from..]);
        Some(edited)
    };
    let quotes = vec![
        replacement((9, 9), "\"", 7, true),
        replacement((5, 5), "\"", 7, false),
    ];
    assert_eq!(fixed(quotes).unwrap(), "echo \"$foo\"");
    // `beforeStart` の後のものは後ろに、`afterEnd` の後のものは前に入る。
    let at = |text, precedence, is_before| replacement((5, 5), text, precedence, is_before);
    let same = vec![at("2", 2, false), at("1", 3, true), at("3", 1, true)];
    assert_eq!(fixed(same).unwrap(), "echo 132$foo");
    // 3 つ以上でも、置き換えと挿入が混ざっても、まとめて当てる。
    let several = vec![
        replacement((5, 9), "x", 1, true),
        replacement((0, 4), "printf", 1, true),
        replacement((5, 5), "'", 2, false),
        replacement((9, 9), "'", 2, true),
    ];
    assert_eq!(fixed(several).unwrap(), "printf 'x'");
    let overlapping = vec![
        replacement((0, 6), "a", 1, true),
        replacement((5, 9), "b", 1, true),
    ];
    assert_eq!(fixed(overlapping), None);
    assert_eq!(fixed(Vec::new()), None);
}

#[test]
fn only_findings_in_the_range_are_considered_and_merged() {
    let text = ": a\necho $foo $foo\necho $bar\n";
    let (first, bar) = (range_of(text, "$foo"), range_of(text, "$bar"));
    let second = TextRange::new(first.end + 1, first.end + 5);
    let findings = [first, second, bar].map(|range| finding(range, 2154));
    let found = actions(text, &findings, TextRange::new(first.start, second.end));
    assert_eq!(titles(&found), [FOR_COMMAND, FOR_FILE]);
    assert!(found.iter().all(|action| action.fixes == [first, second]));
    let found = actions(text, &findings, TextRange::new(0, bar.end));
    assert_eq!(titles(&found), [FOR_COMMAND, FOR_FILE, FOR_COMMAND]);
    assert_eq!(actions(text, &findings, TextRange::new(0, 1)), []);
}

/// 命令も指摘も多いファイルの全体を尋ねられても、時間が 2 乗にならない。
#[test]
fn a_large_file_is_answered_quickly() {
    let count = 50_000;
    let line = "echo $foo\n";
    let text = line.repeat(count);
    let ranges = (0..count).map(|at| TextRange::at(at * line.len() + 5, 4));
    let findings: Vec<Finding> = ranges.map(|range| finding(range, 2086)).collect();
    let whole = TextRange::at(0, text.len());
    let start = std::time::Instant::now();
    assert_eq!(actions(&text, &findings, whole).len(), count);
    assert!(start.elapsed().as_secs() < 10);
}

#[test]
fn a_real_fix_can_be_applied() {
    let text = "#!/bin/bash\n\techo \"😀\" $1\n";
    let Some(findings) = lint(text) else {
        return;
    };
    let range = range_of(text, "$1");
    let found = actions(text, &findings, range);
    assert!(found[0].is_fix);
    let fixed = apply(text, &found[0]);
    assert_eq!(fixed, "#!/bin/bash\n\techo \"😀\" \"$1\"\n");
    assert_eq!(lint(&fixed).unwrap(), []);
}

#[test]
fn clients_that_cannot_receive_actions_are_not_offered_them() {
    let root = project("actions-unsupported", &[("a.sh", "a=1\n")]);
    let mut client = Client::start();
    let result = client.initialize(&root, &json!({}));
    let announced = &result["capabilities"];
    assert!(announced.get("codeActionProvider").is_none());
    let range = json!({"start": {"line": 0, "character": 0}, "end": {"line": 9, "character": 0}});
    let asked = json!({
        "textDocument": {"uri": uri(&root.join("a.sh"))},
        "range": range,
        "context": {"diagnostics": []},
    });
    let found = client.request("textDocument/codeAction", &asked);
    assert_eq!(found, json!([]));
}

/// 決まった出力を返す、偽の ShellCheck。
#[cfg(unix)]
fn fake(name: &str, comments: &Value) -> (Client, std::path::PathBuf) {
    use std::os::unix::fs::PermissionsExt as _;

    let output = json!({ "comments": comments }).to_string();
    let script = "#!/bin/sh\ncat > /dev/null\ncat \"$(dirname \"$0\")/output\"\n";
    let root = project(name, &[("shellcheck", script), ("output", &output)]);
    let program = root.join("shellcheck");
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let kinds = json!({"codeActionKind": {"valueSet": ["quickfix"]}});
    let declared = json!({"textDocument": {
        "codeAction": {"codeActionLiteralSupport": kinds, "isPreferredSupport": true},
    }});
    let mut client = Client::start();
    let result = client.initialize(&root, &declared);
    let announced = &result["capabilities"]["codeActionProvider"];
    assert_eq!(announced["codeActionKinds"], json!(["quickfix"]));
    let settings = json!({"settings": {"bashIde": {"shellcheckPath": program}}});
    client.notify("workspace/didChangeConfiguration", &settings);
    (client, root.join("a.sh"))
}

/// 2 行目の `column` から `end` までを、`text` に置き換える指摘。
#[cfg(unix)]
fn comment(column: u32, end: u32, text: &str) -> Value {
    let place = json!({"line": 2, "endLine": 2, "column": column, "endColumn": end});
    let mut fix = place.clone();
    fix["precedence"] = json!(7);
    fix["insertionPoint"] = json!("afterEnd");
    fix["replacement"] = json!(text);
    let mut comment = place;
    comment["file"] = json!("-");
    comment["level"] = json!("info");
    comment["code"] = json!(2086);
    comment["message"] = json!("quote");
    comment["fix"] = json!({"replacements": [fix]});
    comment
}

#[cfg(unix)]
#[test]
fn actions_are_offered_for_the_known_diagnostics() {
    let (mut client, path) = fake("actions-offered", &json!([comment(8, 10, "\"$1\"")]));
    client.did_open(&path, ": a\necho 😀$1\n");
    let document = json!({"uri": uri(&path)});
    let report = client.request(
        "textDocument/diagnostic",
        &json!({"textDocument": document}),
    );
    let known = &report["items"];
    let range = &known[0]["range"];
    // `😀` は、UTF-16 では 2 つ。
    assert_eq!(range["start"], json!({"line": 1, "character": 8}));
    let mut ask = |only: Value| {
        let mut context = json!({"diagnostics": known});
        if !only.is_null() {
            context["only"] = only;
        }
        client.request(
            "textDocument/codeAction",
            &json!({"textDocument": document, "range": range, "context": context}),
        )
    };
    let found = ask(Value::Null);
    let titles: Vec<&str> = found
        .as_array()
        .unwrap()
        .iter()
        .map(|action| action["title"].as_str().unwrap())
        .collect();
    assert_eq!(
        titles,
        [
            "Apply fix for SC2086",
            "Disable ShellCheck rule SC2086 for this command",
            "Disable ShellCheck rule SC2086 for the entire file",
        ]
    );
    let edits = |number: usize| &found[number]["edit"]["changes"][uri(&path)];
    assert_eq!(*edits(0), json!([{"range": range, "newText": "\"$1\""}]));
    let start = json!({"line": 1, "character": 0});
    let expected = json!([{
        "range": {"start": start, "end": start},
        "newText": "# shellcheck disable=SC2086\n",
    }]);
    assert_eq!(*edits(1), expected);
    // 直すものだけを勧める。
    assert_eq!(found[0]["isPreferred"], true);
    assert!(found[1].get("isPreferred").is_none());
    for action in found.as_array().unwrap() {
        assert_eq!(action["diagnostics"], *known);
    }
    assert_eq!(ask(json!(["quickfix"])), found);
    assert_eq!(ask(json!(["refactor", "quickfix.other"])), json!([]));
}

/// 本文を写した直し方は、相手の文書の片側だけの文字を壊すので、返さない。
#[cfg(unix)]
#[test]
fn a_lone_surrogate_is_not_overwritten() {
    let comments = json!([comment(6, 9, "\"\u{FFFD}$1\"")]);
    let (mut client, path) = fake("actions-halves", &comments);
    let document = json!({"uri": uri(&path)});
    client.did_open(&path, "");
    // 片側だけの文字は、Rust の文字列では書けない。
    let change = json!({"jsonrpc": "2.0", "method": "textDocument/didChange", "params": {
        "textDocument": {"uri": uri(&path), "version": 2},
        "contentChanges": [{"text": "TEXT"}],
    }});
    let change = change
        .to_string()
        .replace("TEXT", ": a\\necho \\ud83d$1\\n");
    client.write(&change);
    let place = json!({"line": 1, "character": 6});
    let asked = json!({
        "textDocument": document,
        "range": {"start": place, "end": place},
        "context": {"diagnostics": []},
    });
    let found = client.request("textDocument/codeAction", &asked);
    let titles: Vec<&Value> = found
        .as_array()
        .unwrap()
        .iter()
        .map(|action| &action["title"])
        .collect();
    assert_eq!(
        titles,
        [
            "Disable ShellCheck rule SC2086 for this command",
            "Disable ShellCheck rule SC2086 for the entire file",
        ]
    );
}
