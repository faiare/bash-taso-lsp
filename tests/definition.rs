//! 定義へ移動。

use bash_taso_lsp::definition::definitions;
use serde_json::{Value, json};

use client::{Client, at, project, uri};
use marked::{Project, show};

#[allow(dead_code, reason = "一部の項目だけを使う")]
mod client;
mod marked;

/// カーソルの語の定義が、ちょうど `«…»` になる。
#[track_caller]
fn check(files: &[(&str, &str)]) {
    let project = Project::new(files);
    let found = definitions(&project.origin(), project.offset).expect("語がない");
    let mut shown: Vec<_> = found
        .targets
        .iter()
        .map(|target| show(&target.path, target.range))
        .collect();
    shown.sort();
    assert_eq!(shown, project.places, "{files:?}");
}

#[test]
fn names_lead_to_the_closest_declaration_before_them() {
    for source in [
        "a=1\n«a=2»\necho $$0a\na=3",
        "f() { :; }\n«f() { :; }»\n$0f\nf() { :; }",
        "for «i» in 1 2; do\n echo \"$$0i\"\ndone",
        "read -r «name»\necho \"$$0name\"",
        ": \"${«A»:=1}\"\necho \"$$0A\"",
        "a=1\nf() {\n local «a=2»\n echo $$0a\n}",
        "a=1\nf() {\n local «a»\n echo $$0a\n}",
        "echo \"$name\"; read «name»; echo \"$$0name\"",
    ] {
        check(&[("a.sh", source)]);
    }
}

#[test]
fn a_function_can_call_what_is_defined_later() {
    for source in [
        "function foo {\n $0bar\n}\n«function bar {\n echo\n}»\nfoo",
        "foo() {\n $0bar\n}\n«bar() { :; }»\nbar() { :; }",
        // 関数の外の呼び出し、変数、同じ関数の中の後の定義は、まだ使えない。
        "$0bar\nbar() { :; }",
        "foo() {\n echo \"$$0bar\"\n}\nbar() { :; }",
        "foo() {\n $0bar\n bar() { :; }\n}\nfoo",
        "echo \"$$0later\"\nlater=1",
        "echo \"$$0name\"; read name",
    ] {
        check(&[("a.sh", source)]);
    }
}

#[test]
fn declarations_in_sourced_files_are_found() {
    check(&[
        ("a.sh", "source ./b.sh\n«f() { :; }»\n$0f"),
        ("b.sh", ". ./c.sh"),
        (
            "c.sh",
            "f() { :; }\n«f() { echo; }»\nif a; then f() { :; }; fi",
        ),
        ("other.sh", "f() { :; }"),
    ]);
}

#[test]
fn source_commands_lead_to_the_file() {
    let files = [
        ("b.sh", "«»f() { :; }"),
        ("a.sh", "[ a ] && source \"./$0b.sh\" x; f"),
    ];
    check(&files);
    let project = Project::new(&files);
    let found = definitions(&project.origin(), project.offset).unwrap();
    let source = &project.origin().tree.source;
    assert_eq!(found.origin.of(source), "source \"./b.sh\" x");
    // 見つからないファイルは、ただの語。
    check(&[("a.sh", "source ./$0none.sh")]);
    let nothing = Project::new(&[("a.sh", "a=1\n$0\nb=2")]);
    assert_eq!(definitions(&nothing.origin(), nothing.offset), None);
}

#[test]
fn links_are_sent_only_to_clients_that_accept_them() {
    let main = "source './lib #1 é.sh'\ngréet=1; greet\n";
    let library = "# 挨拶\n  greet() { echo 'é'; }\n";
    let root = project(
        "navigation-definition",
        &[("main.sh", main), ("lib #1 é.sh", library)],
    );
    let (path, target) = (root.join("main.sh"), uri(&root.join("lib #1 é.sh")));
    let range = |line, start, end| json!({"start": {"line": line, "character": start}, "end": {"line": line, "character": end}});

    let mut client = Client::open(&root, &json!({}));
    let whole = range(1, 2, 23);
    assert_eq!(
        client.definition(&path, (1, 10)),
        json!([{"uri": target, "range": whole}])
    );
    assert_eq!(
        client.definition(&path, (0, 10)),
        json!([{"uri": target, "range": range(0, 0, 0)}])
    );
    assert_eq!(client.definition(&path, (2, 0)), Value::Null);

    let accepts = json!({"textDocument": {"definition": {"linkSupport": true}}});
    let mut client = Client::open(&root, &accepts);
    assert_eq!(
        client.definition(&path, (1, 10)),
        json!([{
            "originSelectionRange": range(1, 9, 14),
            "targetUri": target,
            "targetRange": whole,
            "targetSelectionRange": range(1, 2, 7),
        }])
    );
}

/// 開いている文書では、保存していない内容の宣言へ。
#[test]
fn unsaved_contents_are_used() {
    let files = [("a.sh", "source ./b.sh\nf\n"), ("b.sh", "f() { :; }\n")];
    let root = project("navigation-unsaved", &files);
    let mut client = Client::open(&root, &json!({}));
    client.did_open(&root.join("b.sh"), "\n\nf() { :; }\n");
    let found = client.defined(&root.join("a.sh"), (1, 0));
    assert_eq!(found, [("b.sh".to_owned(), 2)]);
}

/// 作業フォルダーの外のファイルは、初めの索引作りの後で読む。設定を待つ間に届いた要求にも、それから答える。
#[test]
fn a_request_sent_before_the_settings_waits_for_sourced_files() {
    // 読み終える前に答えれば必ず分かるよう、読むのに時間のかかる大きさにする。
    let library = format!("f() {{ :; }}\n{}", "echo $a\n".repeat(30_000));
    let files = [
        ("a.sh", "source ./b.sh\nf\n"),
        ("b.sh", &library),
        ("folder/c.sh", ""),
    ];
    let root = project("navigation-first-request", &files);
    let mut client = Client::open(
        &root.join("folder"),
        &json!({"workspace": {"configuration": true}}),
    );
    client.did_open(&root.join("a.sh"), files[0].1);
    let asked = client.send("textDocument/definition", &at(&root.join("a.sh"), 1, 0));
    let settings = loop {
        let message = client.receive();
        if message["method"] == "workspace/configuration" {
            break message["id"].clone();
        }
    };
    let answer = json!({"jsonrpc": "2.0", "id": settings, "result": [null]});
    client.write(&answer.to_string());
    let found = client.response(asked);
    assert_eq!(found["result"][0]["uri"], json!(uri(&root.join("b.sh"))));
}
