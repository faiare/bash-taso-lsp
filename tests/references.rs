//! 参照と、同じ名前の強調。

use std::sync::atomic::AtomicBool;

use bash_taso_lsp::origin::word_at;
use bash_taso_lsp::references::references;
use serde_json::{Value, json};

use client::{Client, at, project, uri};
use marked::{Project, show};

#[allow(dead_code, reason = "一部の項目だけを使う")]
mod client;
mod marked;

/// カーソルの語の参照が、ちょうど `«…»` になる。
#[track_caller]
fn check(files: &[(&str, &str)]) {
    let project = Project::new(files);
    let origin = project.origin();
    let word = word_at(origin.tree, project.offset).expect("語がない");
    let found = references(&origin, word, &AtomicBool::new(false)).unwrap();
    let shown = found.iter().flat_map(|file| {
        let ranges = file.ranges.iter();
        ranges.map(|range| show(&file.path, *range))
    });
    let mut shown: Vec<_> = shown.collect();
    shown.sort();
    assert_eq!(shown, project.places, "{files:?}");
}

/// スコープも `source` のつながりも見ない。
#[test]
fn every_same_name_is_found() {
    check(&[
        (
            "a.sh",
            "«$0x»=1\nf() { local «x»=\"$«x»\"; «x»+=1; }\n(read «x» '«x»')\necho x \"${«x»:-x}\" # x\n",
        ),
        ("b.sh", "«x»() { :; }\n«x»\nxx=1\n"),
        ("c.sh", "echo x xx\n"),
    ]);
    check(&[
        ("a.sh", "«ec$0ho» echo\n"),
        ("b.sh", "a=$(«echo» 1)\n«echo»() { :; }"),
    ]);
}

#[test]
fn a_cancelled_search_has_no_answer() {
    let project = Project::new(&[("a.sh", "$0x=1")]);
    let found = references(&project.origin(), "x", &AtomicBool::new(true));
    assert_eq!(found, None);
}

/// 見つかった所の、ファイルの名前・行・列。
fn places(found: &Value) -> Vec<(String, u64, u64)> {
    let found = found.as_array().unwrap().iter();
    let found = found.map(|found| {
        let uri = found["uri"].as_str().unwrap_or_default();
        let start = &found["range"]["start"];
        let name = uri.rsplit('/').next().unwrap().to_owned();
        let number = |name: &str| start[name].as_u64().unwrap();
        (name, number("line"), number("character"))
    });
    found.collect()
}

#[test]
fn the_asked_place_is_left_out_on_request() {
    let root = project(
        "navigation-references",
        &[
            ("a.sh", "é=1; level=1\necho '𠮷' $level\n\n"),
            ("b.sh", "echo $level\n"),
        ],
    );
    let mut client = Client::open(&root, &json!({}));
    let path = root.join("a.sh");
    // まだ保存していないものも探す。
    client.did_open(&root.join("new.sh"), "\nlevel=2\n");
    let mut ask = |line, column, includes| {
        let mut params = at(&path, line, column);
        params["context"] = json!({"includeDeclaration": includes});
        client.request("textDocument/references", &params)
    };
    let owned = |name: &str, line, column| (name.to_owned(), line, column);
    let all = [
        owned("a.sh", 0, 5),
        owned("a.sh", 1, 11),
        owned("b.sh", 0, 6),
        owned("new.sh", 1, 0),
    ];
    assert_eq!(places(&ask(1, 12, true)), all);
    assert_eq!(
        places(&ask(1, 12, false)),
        [all[0].clone(), all[2].clone(), all[3].clone()]
    );
    assert_eq!(ask(2, 0, true), Value::Null);
}

#[test]
fn same_names_in_the_document_are_highlighted() {
    let source = "readonly FOO=1\nf() { local FOO; }\necho \"$FOO\"\n";
    let root = project("navigation-highlight", &[("a.sh", source)]);
    let mut client = Client::open(&root, &json!({}));
    let path = root.join("a.sh");
    let mut ask =
        |line, column| client.request("textDocument/documentHighlight", &at(&path, line, column));
    let found: Vec<_> = places(&ask(2, 8))
        .into_iter()
        .map(|(_, line, column)| (line, column))
        .collect();
    assert_eq!(found, [(0, 9), (1, 12), (2, 7)]);
    // 予約語は、名前ではない。
    assert_eq!(ask(0, 0), json!([]));
    let other = json!({"textDocument": {"uri": uri(&root.join("none.sh"))}, "position": {"line": 0, "character": 0}});
    let answer = client.request("textDocument/documentHighlight", &other);
    assert_eq!(answer, Value::Null);
}
