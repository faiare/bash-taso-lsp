//! 名前の変更。

use std::collections::BTreeMap;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use bash_taso_lsp::declarations::SymbolKind;
use bash_taso_lsp::rename::{Refusal, check as check_name, rename, target};
use serde_json::{Value, json};

use client::{Client, at, project, uri};
use marked::{Project, show};

#[allow(dead_code, reason = "一部の項目だけを使う")]
mod client;
mod marked;

fn renamed(project: &Project) -> Vec<String> {
    let origin = project.origin();
    let target = target(origin.tree, project.offset).expect("変えられるものがない");
    let found = rename(&origin, target, project.offset, &AtomicBool::new(false)).unwrap();
    let shown = found.iter().flat_map(|file| {
        let ranges = file.ranges.iter();
        ranges.map(|range| show(&file.path, *range))
    });
    let mut shown: Vec<_> = shown.collect();
    shown.sort();
    shown
}

/// `«…»` のすべてを、ちょうど変える。どの `«…»` から尋ねても同じ。
#[track_caller]
fn check_with(files: &[(&str, &str)], everything: bool) {
    for (index, (_, source)) in files.iter().enumerate() {
        for (place, mark) in source.match_indices('«') {
            let mut asked = (*source).to_owned();
            asked.insert_str(place + mark.len(), "$0");
            let mut files = files.to_vec();
            files[index].1 = &asked;
            let mut project = Project::new(&files);
            project.everything = everything;
            assert_eq!(renamed(&project), project.places, "{asked}");
        }
    }
}

#[track_caller]
fn check(source: &str) {
    check_with(&[("a.sh", source)], false);
}

#[test]
fn variables_and_functions_are_apart() {
    check("«x»=1\nx() { echo $«x»; x; }\nx\n");
    check("x=1\n«x»() { echo $x; «x»; }\n«x»\n");
}

#[test]
fn undeclared_names_are_changed_in_the_file() {
    check("echo \"$«HOME»\"\nls \"${«HOME»%/}\"");
    check("«ls» a\nb=$(«ls»)\necho ls");
}

#[test]
fn names_local_to_a_function_stay_in_it() {
    check("«x»=1\nf() {\n echo $«x»\n local x=2\n echo $x\n}\necho $«x»");
    check(
        "x=1\nf() {\n x=0\n local a «x»=2 b\n echo $«x»\n g() { «x»=3; }\n (echo $«x»; declare x=3; echo $x)\n}\necho $x",
    );
    check("x=1\nf() {\n if a; then\n  declare «x»\n  «x»=2\n fi\n}\n");
    // 1 行でも同じ。
    check("«x»=1; f() { local x=2; echo $x; }; echo $«x»");
    check("x=1; f() { local «x»=2; echo $«x»; } >&2; echo $x");
}

/// 関数の中の、その関数だけのものでない代入は、ファイル全体のもの。
#[test]
fn assignments_in_functions_are_global() {
    check("f() { «x»=1; }\necho $«x»");
    check("f() { declare -g «x»=1; echo $«x»; }\necho $«x»");
    check("f() { local x; x=2; }\n«x»=1\necho $«x»");
}

#[test]
fn names_in_a_subshell_stay_in_it() {
    check("«x»=1\n(\n echo $«x»\n x=2\n echo $x\n)\necho $«x»");
    check("x=1\n(\n «x»=2\n echo $«x»\n)\necho $x");
    check("f() (\n «x»=2\n echo $«x»\n)\necho $x");
    check("«g»() { :; }\n(\n «g»\n g() { :; }\n g\n)\n«g»");
    check("g() { :; }\n(\n «g»() { :; }\n «g»\n)\ng");
    // サブシェルの中の関数で決めたものも、サブシェルだけのもの。
    check("f() (\n g() {\n  «f»() { :; }\n  «f»\n }\n g\n)\nf");
    check("x=1\n(\n f() { «x»=2; echo $«x»; }\n f; echo $«x»\n)\necho $x");
    // 値がなければ入れるだけなので、外のものかもしれない。
    check("(echo \"${«x»:=1}\"; echo $«x»)\necho $«x»");
}

/// `a=$a` の `$a` は、この代入より前のもの。
#[test]
fn self_assignments_are_told_apart() {
    check("«x»=1\n(x=$«x»; echo $x)\necho $«x»");
    check("«x»=1\nf() { local y=2 x=$«x» z=$«x»; echo $x; }\n«x»=$«x»");
    check("f() { local «x»=1; g() ( x=$«x»; h() { declare x=\"$x\"; } ); }");
}

#[test]
fn inputs_of_read_are_variables() {
    check("read -r «x» «x» -p x\necho $«x» x");
    check("read -rp x -a «x»\nmapfile -t '«x»'\necho \"${«x»[1]}\"");
    check("while read -r «x»; do echo \"$«x»\"; done < x");
    check("read «x»\nf() {\n read «x»\n local x\n read x\n}\n(echo $«x»; read x; echo $x)");
}

/// 尋ねられた所より後ろの宣言は、同じ行でも、元の宣言ではない。
#[test]
fn later_declarations_on_the_line_are_not_the_origin() {
    for declaring in ["«x»=1", "read «x»", "declare «x»"] {
        let source = format!("echo $«$0x»; {declaring}; echo $«x»");
        let project = Project::new(&[("a.sh", &source)]);
        assert_eq!(renamed(&project), project.places, "{source}");
    }
}

#[test]
fn sourcing_files_are_changed_too() {
    let files = [
        ("a.sh", "source ./b.sh\n«x»=1; f() { local x=$«x»; }"),
        ("b.sh", ". ./c.sh\necho $«x»"),
        ("c.sh", "f() { local x; }\n«x»=0"),
        ("d.sh", "source ./c.sh\n(x=1)"),
        ("other.sh", "x=1"),
    ];
    check_with(&files, false);
    // 関数の中だけのものは、ほかのファイルに広げない。
    check_with(
        &[
            ("a.sh", "source ./b.sh\nx=1"),
            ("b.sh", "f() { local «x»; «x»=2; }"),
        ],
        false,
    );
}

#[test]
fn unsourced_files_are_changed_only_with_the_setting() {
    let files = [("a.sh", "«x»=1"), ("b.sh", "echo $x")];
    check_with(&files, false);
    let files = [
        ("a.sh", "«x»=1"),
        ("b.sh", "echo $«x»\n(x=2)"),
        ("c.sh", "echo $«x»"),
    ];
    check_with(&files, true);
}

/// 尋ねられた所は、必ず変わる。
#[test]
fn the_asked_name_is_always_changed() {
    let source = "a=$a; f() { a=$a; local a=$a b=$a a; (a=$a; read a a; for a in $a; do a=$(a=$a; echo $a); done); }
declare a=$a a[a]=1; echo ${b:-$a} ${a:=$a}; (: ${a:=$a}; a() { a; }; a; export a); a() (a; typeset -g a); f() { local $o a; a; } >$a
read a <<< \"$a\"; readonly a; unset a; a=1 a $a; ((a++)); a+=($a $(a))";
    let mut asked = 0;
    for (place, _) in source.match_indices('a') {
        let mut marked = source.to_owned();
        marked.insert_str(place, "$0");
        let project = Project::new(&[("a.sh", &marked)]);
        let Some(target) = target(project.origin().tree, project.offset) else {
            continue;
        };
        asked += 1;
        let range = show(project.origin().path, target.range);
        assert!(renamed(&project).contains(&range), "{marked}");
    }
    assert!(asked > 30, "{asked}");
}

#[test]
fn only_names_can_be_renamed() {
    for source in [
        "# $0comment",
        "echo $$0_",
        "$0_=\"a\"",
        "echo $$01",
        "echo $0word",
        "echo \"te$0xt\"",
        "i$0f a; then b; fi",
        "read -p $0x y",
        "co$0proc worker { cat; }",
        "t$0ime ls",
        "f() { <<EOF\na\nE$0OF\n}",
        "f() { <<-'EOF'\na\nE$0OF\n}",
    ] {
        let project = Project::new(&[("a.sh", source)]);
        let origin = project.origin();
        assert_eq!(target(origin.tree, project.offset), None, "{source}");
    }
}

#[test]
fn new_names_are_checked() {
    for new in ["_", "", "2", "1abc", "ab%c", "a b", "é"] {
        let checked = check_name(SymbolKind::Variable, new);
        assert_eq!(checked, Err(Refusal::VariableName), "{new}");
    }
    for new in ["$", "new$name", "", "a b", "a;b", "#a", "a()", "if"] {
        let checked = check_name(SymbolKind::Function, new);
        assert_eq!(checked, Err(Refusal::FunctionName), "{new}");
    }
    assert_eq!(check_name(SymbolKind::Variable, "_a1"), Ok(()));
    assert_eq!(check_name(SymbolKind::Function, "a-b:c.d"), Ok(()));
}

/// 大きなファイルや深い入れ子でも、2 乗の時間をかけない。
#[test]
fn large_sources_are_renamed_quickly() {
    let nested = |around: [&str; 2], inner: &str| {
        let [before, after] = around.map(|part| part.repeat(10_000));
        format!("{before}{inner}{after}")
    };
    for source in [
        "$0a=1\n".to_owned() + &"a=$a; (a=$a); f() { local a=$a a; }\n".repeat(20_000),
        "$0a=1\nlocal ".to_owned() + &"a b=$a ".repeat(50_000),
        "$0a=1\nf() { local ".to_owned() + &"b=$a ".repeat(50_000) + "; }\n",
        "$0a=1\nf() { local ".to_owned() + &"a ".repeat(50_000) + "; }\n",
        "$0a=1\nf() { local b".to_owned() + &" b=$(local c=$a) a".repeat(20_000) + "; }\n",
        "$0a=1\n".to_owned() + &nested(["f() { (echo $a; ", "); }; "], ""),
        nested(["f() { (echo $a; ", "); }; "], "echo $$0a"),
        nested(["(echo $a ${b:=1}; ", "); "], "echo $$0a"),
    ] {
        let project = Project::new(&[("a.sh", &source)]);
        let start = Instant::now();
        assert!(!renamed(&project).is_empty());
        assert!(
            start.elapsed() < Duration::from_secs(3),
            "{:?}",
            start.elapsed()
        );
    }
}

const FILES: [(&str, &str); 2] = [("a.sh", "source ./b.sh\necho '𠮷' $x\n"), ("b.sh", "x=1\n")];

fn edit(start: [u32; 2]) -> Value {
    let [line, character] = start;
    json!({
        "range": {
            "start": {"line": line, "character": character},
            "end": {"line": line, "character": character + 1},
        },
        "newText": "new",
    })
}

fn asked(path: &std::path::Path, new: &str) -> Value {
    let mut params = at(path, 1, 11);
    params["newName"] = json!(new);
    params
}

#[test]
fn edits_take_the_form_the_client_accepts() {
    let root = project("navigation-rename", &FILES);
    let (path, library) = (root.join("a.sh"), root.join("b.sh"));
    let (first, second) = (edit([1, 11]), edit([0, 0]));

    let mut client = Client::open(&root, &json!({}));
    let changed = client.request("textDocument/rename", &asked(&path, "new"));
    let expected = BTreeMap::from([(uri(&path), [&first]), (uri(&library), [&second])]);
    assert_eq!(changed, json!({"changes": expected}));

    let accepts = json!({"workspace": {"workspaceEdit": {"documentChanges": true}}});
    let mut client = Client::open(&root, &accepts);
    client.did_open(&path, FILES[0].1);
    let changed = client.request("textDocument/rename", &asked(&path, "new"));
    let changes = changed["documentChanges"].as_array().unwrap();
    let of = |path| {
        let mut changes = changes.iter();
        let change = changes.find(|change| change["textDocument"]["uri"] == uri(path));
        change.unwrap()
    };
    assert_eq!(changes.len(), 2);
    assert!(of(&path)["textDocument"]["version"].is_i64());
    assert_eq!(of(&library)["textDocument"]["version"], Value::Null);
    assert_eq!(of(&path)["edits"], json!([first]));
    assert_eq!(of(&library)["edits"], json!([second]));
}

#[test]
fn the_client_can_ask_before_renaming() {
    let root = project("navigation-prepare", &FILES);
    let path = root.join("a.sh");
    let prepares = json!({"textDocument": {"rename": {"prepareSupport": true}}});
    let mut client = Client::open(&root, &prepares);
    let range = client.request("textDocument/prepareRename", &at(&path, 1, 11));
    assert_eq!(range, edit([1, 11])["range"]);
    let nothing = client.request("textDocument/prepareRename", &at(&path, 1, 6));
    assert_eq!(nothing, Value::Null);
    let mut params = at(&path, 1, 6);
    params["newName"] = json!("new");
    assert_eq!(client.request("textDocument/rename", &params), Value::Null);

    let id = client.send("textDocument/rename", &asked(&path, "1a"));
    let refused = client.response(id);
    assert_eq!(refused["error"]["message"], "変数の名前として正しくない");
}

/// here-document の区切りと似ていても、名前が違えば変えられる。
#[test]
fn words_that_only_look_like_delimiters_are_changed() {
    check("«EOF»() { :; }\ncat <<EOF2\nEOF2\n«EOF»\n");
    check("«EOF»() { :; }\ncat <<<EOF\n«EOF»\n");
}
