//! ファイルのアウトラインと、名前による宣言の検索。

use std::fmt::Write as _;

use bash_taso_lsp::symbols::{Item, declared, outline};
use bash_taso_lsp::syntax::Tree;
use serde_json::{Value, json};

use client::{Client, project, uri};

#[allow(dead_code, reason = "一部の項目だけを使う")]
mod client;

fn describe(source: &str, items: &[Item], depth: usize, written: &mut String) {
    for Item { symbol, children } in items {
        assert_eq!(symbol.name_range.of(source), &*symbol.name);
        let indent = "  ".repeat(depth);
        writeln!(written, "{indent}{:?} {}", symbol.kind, symbol.name).unwrap();
        describe(source, children, depth + 1, written);
    }
}

#[track_caller]
fn check(source: &str, expected: &str) {
    let mut written = String::new();
    let items = outline(declared(&Tree::parse(source)));
    describe(source, &items, 0, &mut written);
    assert_eq!(written, expected, "{source}");
}

/// 変数は、関数ごとに初めのものだけ。関数は、定義ごと。
#[test]
fn declarations_are_nested_in_their_functions() {
    check(
        "value=1\nvalue=2\nf() { local value=1; value=2; g() { value=3; }; read name; }\nf() { local value=2; }\nlast=1",
        "Variable value
Function f
  Variable value
  Function g
    Variable value
  Variable name
Function f
  Variable value
Variable last
",
    );
    check(
        "f() (a=1)\nb=$(c=1)",
        "Function f\n  Variable a\nVariable b\nVariable c\n",
    );
}

/// 深い入れ子でも、スタックを使い切らず、相手の読める深さに収める。
#[test]
fn deep_nesting_is_flattened() {
    let depth = 5000;
    let source = "f() { a=1; ".repeat(depth) + &"}; ".repeat(depth);
    let mut items = &outline(declared(&Tree::parse(source)))[..];
    let (mut levels, mut count) = (0, 0);
    while !items.is_empty() {
        levels += 1;
        count += items.len();
        items = items
            .iter()
            .find(|item| !item.children.is_empty())
            .map_or(&[], |item| &item.children);
    }
    assert!(levels <= 32, "{levels}");
    assert_eq!(count, depth * 2);
}

fn range(start: [u32; 2], end: [u32; 2]) -> Value {
    let place = |[line, character]: [u32; 2]| json!({"line": line, "character": character});
    json!({"start": place(start), "end": place(end)})
}

#[test]
fn the_outline_takes_the_form_the_client_accepts() {
    let root = project("navigation-outline", &[("a.sh", "f() {\n  é=1; b=2\n}\n")]);
    let path = root.join("a.sh");
    let document = json!({"textDocument": {"uri": uri(&path)}});
    let (whole, inner) = (range([0, 0], [2, 1]), range([1, 7], [1, 10]));

    let mut client = Client::open(&root, &json!({}));
    let flat = client.request("textDocument/documentSymbol", &document);
    assert_eq!(
        flat,
        json!([
            {"name": "f", "kind": 12, "location": {"uri": uri(&path), "range": whole}},
            {"name": "b", "kind": 13, "location": {"uri": uri(&path), "range": inner}, "containerName": "f"},
        ])
    );

    let nests =
        json!({"textDocument": {"documentSymbol": {"hierarchicalDocumentSymbolSupport": true}}});
    let mut client = Client::open(&root, &nests);
    let nested = client.request("textDocument/documentSymbol", &document);
    assert_eq!(
        nested,
        json!([{
            "name": "f", "kind": 12, "range": whole, "selectionRange": range([0, 0], [0, 1]),
            "children": [
                {"name": "b", "kind": 13, "range": inner, "selectionRange": range([1, 7], [1, 8])},
            ],
        }])
    );
    let none = json!({"textDocument": {"uri": uri(&root.join("none.sh"))}});
    let answer = client.request("textDocument/documentSymbol", &none);
    assert_eq!(answer, json!([]));
}

#[test]
fn names_are_searched_by_letters_in_order() {
    let root = project(
        "navigation-search",
        &[
            (
                "a.sh",
                "npm_config_loglevel=1\nf() { npm_config_loglevel=2; }\n",
            ),
            ("b.sh", "npm_config_loglevel() { :; }\nLOG=1\n"),
        ],
    );
    let mut client = Client::open(&root, &json!({}));
    let mut search = |query: &str| -> Vec<String> {
        let found = client.request("workspace/symbol", &json!({"query": query}));
        let found = found.as_array().unwrap().iter().map(|symbol| {
            let uri = symbol["location"]["uri"].as_str().unwrap();
            let name = symbol["name"].as_str().unwrap();
            format!("{}:{name}", uri.rsplit('/').next().unwrap())
        });
        found.collect()
    };
    let both = ["a.sh:npm_config_loglevel", "b.sh:npm_config_loglevel"];
    for query in ["npm_config_loglevel", "config_log", "npmloglevel"] {
        assert_eq!(search(query), both, "{query}");
    }
    assert_eq!(search("LOG"), ["b.sh:LOG"]);
    assert_eq!(search("levelnpm"), [""; 0]);
    assert_eq!(search("").len(), 4);
}
