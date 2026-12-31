//! 変数と関数の宣言。

use bash_taso_lsp::declarations::{self, Symbol, SymbolKind};
use bash_taso_lsp::syntax::Tree;

fn names(symbols: &[Symbol]) -> Vec<&str> {
    symbols.iter().map(|symbol| &*symbol.name).collect()
}

/// `line` 行 `column` バイト目から見える、名前と行。変数だけ。
fn variables(source: &str, line: u32, column: u32) -> Vec<(String, u32)> {
    let mut found = visible(source, line, column);
    found.retain(|symbol| symbol.kind == SymbolKind::Variable);
    let found = found.into_iter();
    found
        .map(|symbol| (symbol.name.into(), symbol.line))
        .collect()
}

fn visible(source: &str, line: u32, column: u32) -> Vec<Symbol> {
    let tree = Tree::parse(source);
    declarations::visible(&tree, tree.line_start(line) + column)
}

/// `line` 行の `word` から見える、`word` の宣言の行。
fn definition(source: &str, word: &str, line: usize) -> Vec<u32> {
    let column = source.lines().nth(line).unwrap().find(word).unwrap() + 1;
    let found = visible(source, line.try_into().unwrap(), column.try_into().unwrap());
    let same = found.into_iter().filter(|symbol| &*symbol.name == word);
    same.map(|symbol| symbol.line).collect()
}

fn last_line(source: &str) -> u32 {
    source.matches('\n').count().try_into().unwrap()
}

#[test]
fn symbols_know_where_they_are_written() {
    let source = "f() {\n  local x=1\n}\nread -r 'y'\n";
    let tree = Tree::parse(source);
    let found = declarations::all(&tree);
    let texts = |symbol: &Symbol| {
        let whole = symbol.range.of(source).to_owned();
        (whole, symbol.name_range.of(source).to_owned(), symbol.line)
    };
    let found: Vec<_> = found
        .iter()
        .map(|symbol| (texts(symbol), symbol.kind, symbol.container.as_deref()))
        .collect();
    let text = |whole: &str, name: &str, line| (whole.to_owned(), name.to_owned(), line);
    assert_eq!(
        found,
        [
            (
                text("f() {\n  local x=1\n}", "f", 0),
                SymbolKind::Function,
                None
            ),
            (text("x=1", "x", 1), SymbolKind::Variable, Some("f")),
            (text("y", "y", 3), SymbolKind::Variable, None),
        ]
    );
}

#[test]
fn sourced_declarations_are_the_last_ones_outside_functions_and_ifs() {
    let source = "\
a=1
b=2
a=3
f() { inside=1; g() { :; }; }
if true; then maybe=1; fi
for i in 1; do looped=1; done
: \"${DEFAULT:=x}\"
export exported=1
declare -r declared=2
f() { :; }
read -r input
(read -r lost; kept=1)
";
    let tree = Tree::parse(source);
    let found = declarations::global(&tree);
    // 名前は、初めに現れた順。
    let expected = [
        "a", "b", "f", "looped", "DEFAULT", "exported", "declared", "input", "kept",
    ];
    assert_eq!(names(&found), expected);
    assert_eq!((found[0].line, found[2].line), (2, 9));
}

#[test]
fn only_plain_defaults_are_declarations() {
    let global = |source: &str| {
        let found = declarations::global(&Tree::parse(source));
        found
            .iter()
            .map(|symbol| symbol.name.to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(global(": \"${A:=1}\" \"${B:=1}\""), ["A"]);
    assert_eq!(global(":  \"$A\""), [""; 0]);
    assert_eq!(global("echo \"${A:=1}\""), [""; 0]);
}

#[test]
fn a_variable_is_listed_once_in_each_function() {
    let source = "\
add_log_entry() {
  local log_level=info
  if test \"$1\"; then
    log_level=warning
  else
    log_level=error
  fi
}
";
    let found = declarations::all(&Tree::parse(source));
    assert_eq!(names(&found), ["add_log_entry", "log_level"]);
    assert_eq!(found[1].line, 1);
    assert_eq!(found[1].container.as_deref(), Some("add_log_entry"));

    let source = "value=global\nvalue=changed\nfirst() { local value=1; value=2; }\nsecond() { local value=1; value=2; }";
    let found = declarations::all(&Tree::parse(source));
    let variables = found
        .iter()
        .filter(|symbol| symbol.kind == SymbolKind::Variable);
    let containers: Vec<_> = variables
        .map(|symbol| symbol.container.as_deref())
        .collect();
    assert_eq!(containers, [None, Some("first"), Some("second")]);

    // 同じ関数を定義し直したものは、別に並べる。
    let found = declarations::all(&Tree::parse(
        "f() { local value=1; }\nf() { local value=2; }",
    ));
    assert_eq!(names(&found), ["f", "value", "f", "value"]);
}

/// 本家の `scope.sh` と同じ組み立て。
#[test]
fn declarations_depend_on_the_scope() {
    let source = "\
x=1
x=2
f() (
  echo outer
)
g() {
  local x=local
  shared=1
  f() {
    echo inner
  }
  echo $x
  f
}
for i in 1 2; do
  echo $i
done
";
    let line = |word: &str, line: u32| {
        let found = visible(source, line, 0).into_iter();
        let found = found.filter(|symbol| &*symbol.name == word);
        found
            .map(|symbol| (symbol.line, symbol.container.map(String::from)))
            .collect::<Vec<_>>()
    };
    let g = || Some("g".to_owned());
    assert_eq!(line("f", 1), []);
    assert_eq!(line("x", 1), [(1, None)]);
    assert_eq!(line("x", 11), [(6, g())]);
    assert_eq!(line("f", 12), [(8, g())]);
    assert_eq!(line("x", 99), [(1, None)]);
    assert_eq!(line("f", 99), [(2, None)]);
    assert_eq!(line("shared", 99), [(7, g())]);
    assert_eq!(definition(source, "$i", 15), [0; 0]);
    let loops = visible(source, 15, 8);
    let variable = loops.iter().find(|symbol| &*symbol.name == "i").unwrap();
    assert_eq!(variable.range.of(source), "i");
    assert_eq!(variable.line, 14);
}

#[test]
fn locals_stay_in_their_function_when_they_are_assigned_again() {
    for command in ["local", "declare", "typeset", "local -a", "declare +g"] {
        let source = format!("f() {{\n  {command} var=value\n  var=changed\n}}\necho $var");
        assert_eq!(variables(&source, 4, 6), [], "{command}");
        let inside = variables(&source, 2, 6);
        assert!(inside.iter().any(|(name, _)| name == "var"), "{command}");
    }
    let source = "f() {\n local first second=1\n if true; then first=2; second=2; fi\n echo $first\n}\necho $first";
    let mut inside: Vec<_> = variables(source, 3, 7)
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    inside.sort();
    assert_eq!(inside, ["first", "second"]);
    assert_eq!(variables(source, last_line(source), 6), []);
}

#[test]
fn assignments_before_or_beside_a_local_are_global() {
    let source = "f() { var=global; local var; var=local; }\necho $var";
    let found = visible(source, 1, 6);
    let found: Vec<_> = found.iter().filter(|one| &*one.name == "var").collect();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].range.start, 6);

    let at = |source: &str| variables(source, last_line(source), 6);
    let var = |line| [("var".to_owned(), line)];
    assert_eq!(
        at("var=global\nf() { local var; var=local; }\necho $var"),
        var(0)
    );
    assert_eq!(
        at("f() { local var; }\ng() { var=global; }\necho $var"),
        var(1)
    );
    assert_eq!(
        at("f() { g() { local var; }; var=global; }\necho $var"),
        var(0)
    );
}

#[test]
fn unclear_locals_do_not_hide_global_assignments() {
    for command in [
        "declare -g var",
        "local -p var",
        "typeset -f var",
        "local --help var",
        "local -Z var",
        "local \"$options\" var",
        "if maybe; then local var; fi",
        "true && local var",
        "printf x | local var",
        "(local var)",
        "echo \"$(local var)\"",
        "local var &",
    ] {
        let source = format!("f() {{\n  {command}\n  var=global\n}}\necho $var");
        let found = variables(&source, 4, 6);
        assert!(found.iter().any(|(name, _)| name == "var"), "{command}");
    }
}

#[test]
fn inputs_are_visible_after_the_command() {
    for command in [
        "read name",
        "read -raname ignored",
        "readarray -td: name <<<\"$2\"",
    ] {
        let found = variables(&format!("{command}\necho $name"), 1, 9);
        assert_eq!(found, [("name".to_owned(), 0)], "{command}");
    }
    let source = "f() {\n local name\n readarray -t name\n echo $name\n}\necho $name";
    assert_eq!(variables(source, 5, 9), []);
    let inside = variables(source, 3, 9);
    assert_eq!(inside.len(), 1);

    for command in ["read name", "mapfile \"name\"", "readarray 'name'"] {
        let source = format!("echo \"$name\"; {command}; echo \"$name\"");
        let column = |at: Option<usize>| u32::try_from(at.unwrap() + 1).unwrap();
        assert_eq!(variables(&source, 0, column(source.find("$name"))), []);
        let after = visible(&source, 0, column(source.rfind("$name")));
        assert_eq!(names(&after), ["name"]);
        assert_eq!(after[0].range.of(&source), "name");
    }
}

#[test]
fn inputs_of_other_processes_are_not_declared() {
    for command in [
        "printf x | mapfile name",
        "echo \"$(mapfile name <<< \"$name\"; echo \"$name\")\"",
        "cat <(readarray name)",
        "mapfile name &",
    ] {
        let source = format!("{command}\necho $name");
        let tree = Tree::parse(&*source);
        assert_eq!(declarations::global(&tree), [], "{command}");
        assert_eq!(declarations::all(&tree), [], "{command}");
        assert_eq!(variables(&source, 1, 9), [], "{command}");
    }
    // サブシェルの中だけで使える。
    let source = "(mapfile name; echo $name)\necho $name";
    assert_eq!(declarations::global(&Tree::parse(source)), []);
    assert_eq!(variables(source, 0, 22).len(), 1);
    assert_eq!(variables(source, 1, 9), []);
}

#[test]
fn functions_can_be_called_before_they_are_defined_only_from_functions() {
    let source = "function foo {\n  bar\n}\nfunction bar {\n  echo in bar\n}\nfoo";
    assert_eq!(definition(source, "bar", 1), [3]);
    let source = "bar() { :; }\nbar() { :; }\nbar\nbar() { :; }";
    assert_eq!(definition(source, "bar", 2), [1]);
    let source = "foo() {\n bar\n}\nbar() { :; }\nbar() { :; }";
    assert_eq!(definition(source, "bar", 1), [3]);
    for (source, word, line) in [
        ("echo \"$later\"\nlater=value", "later", 0),
        ("foo() {\n echo \"$bar\"\n}\nbar() { :; }", "bar", 1),
        ("foo() {\n bar\n bar() { :; }\n}\nfoo", "bar", 1),
        ("bar\nbar() { :; }", "bar", 0),
    ] {
        assert_eq!(definition(source, word, line), [0; 0], "{source}");
    }
}

/// 長い関数の名前を、中の宣言ごとに写さない。
#[test]
fn long_containers_are_cut() {
    let name = "あ".repeat(10_000);
    let tree = Tree::parse(format!("{name}() {{ a=1; }}\n"));
    let found = declarations::all(&tree);
    assert_eq!(*found[0].name, *name);
    let container = found[1].container.as_deref().unwrap();
    assert!(name.starts_with(container));
    assert!((200..=256).contains(&container.len()));
}

/// 添字の中の代入の添字の中の…と続くとき、長い名前を、深さごとに写さない。
#[test]
fn long_subscripts_are_not_names() {
    let tree = Tree::parse("a[$(".repeat(2000) + "b=1" + &")]=1".repeat(2000) + "\nc[1]=2\n");
    assert!(tree.is_complete());
    let found = declarations::all(&tree);
    assert!(
        ["b", "c[1]"]
            .iter()
            .all(|name| names(&found).contains(name))
    );
    let length: usize = found.iter().map(|symbol| symbol.name.len()).sum();
    assert!(length < 500_000, "{length}");
}
