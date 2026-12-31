//! 構文木のたどり方と、`read` などの入力先。

use std::time::{Duration, Instant};

use bash_taso_lsp::declarations;
use bash_taso_lsp::index::Summary;
use bash_taso_lsp::origin::{symbol_at, word_at};
use bash_taso_lsp::syntax::{Field, Kind, MAX_SOURCE, Node, Tree, is_variable_name};
use bash_taso_lsp::text::TextRange;

fn offset(source: &str, needle: &str) -> u32 {
    let at = source
        .find(needle)
        .unwrap_or_else(|| panic!("{needle} がない"));
    u32::try_from(at).unwrap()
}

fn first<'t>(tree: &'t Tree, kind: Kind) -> Node<'t> {
    let mut nodes = tree.root().descendants();
    nodes
        .find(|node| node.kind() == kind)
        .unwrap_or_else(|| panic!("{kind:?} がない"))
}

const SCRIPT: &str = r#"#!/bin/bash
# 日本語のコメント 😀
greet() {
  inner() { (a=1; b=$(c | d) &); }
  local name="$1" other=${2:-あ}
  if [[ -n $name ]]; then echo "hello $name" | tr a-z A-Z; else return 1; fi
}
for i in 1 2 3; do greet "$i" & done
read -r first second <<< "$(greet x)"
cat <<END
$first
END
(cd /tmp && ls -la)
"#;

/// どの節からも、親・子・兄弟が互いに合う。
#[test]
fn nodes_are_linked_consistently() {
    let tree = Tree::parse(SCRIPT);
    assert!(tree.is_complete());
    let root = tree.root();
    assert_eq!(root.kind(), Kind::Program);
    assert!(root.parent().is_none() && !root.has_error());
    let mut count = 0;
    for (at, node) in root.descendants().enumerate() {
        count += 1;
        assert_eq!(node.id() as usize, at);
        let children: Vec<_> = node.children().collect();
        assert_eq!(node.has_children(), !children.is_empty());
        assert!(node.first_child() == children.first().copied());
        assert!(node.last_child() == children.last().copied());
        for (at, child) in children.iter().enumerate() {
            assert!(child.parent() == Some(node));
            assert!(child.is_within(node) && !node.is_within(*child));
            assert!(node.range().contains_range(child.range()));
            assert!(child.next_sibling() == children.get(at + 1).copied());
            let previous = at.checked_sub(1).map(|at| children[at]);
            assert!(child.previous_sibling() == previous);
            let mut before = children[..at].iter().rev();
            let named = before.find(|node| node.is_named()).copied();
            assert!(child.previous_named_sibling() == named);
        }
        assert!(node.ancestors().all(|above| node.is_within(above)));
        // 囲むものは、祖先をたどっても同じ。
        assert!(node.function() == node.ancestor(&[Kind::FunctionDefinition]));
        let is_in = |kinds: &[Kind]| node.ancestor(kinds).is_some();
        assert_eq!(node.is_in_subshell(), is_in(&[Kind::Subshell]));
        let others = [
            Kind::Pipeline,
            Kind::CommandSubstitution,
            Kind::ProcessSubstitution,
        ];
        assert_eq!(node.is_in_other_process(), is_in(&others));
        let mut around = std::iter::once(node).chain(node.ancestors());
        let is_background = around.any(|node| {
            let next = node.next_sibling();
            next.is_some_and(|next| next.kind() == Kind::Ampersand)
        });
        assert_eq!(node.is_in_background(), is_background);
    }
    assert_eq!(count, root.descendants().count());
    assert!(count > 100, "{count}");
}

#[test]
fn walking_skips_what_is_not_entered() {
    let tree = Tree::parse("f() { a; }\nb\n");
    let commands = |enters: &dyn Fn(Node) -> bool| {
        let nodes = tree.root().walk(enters);
        let commands = nodes.filter(|node| node.kind() == Kind::Command);
        commands.map(Node::text).collect::<Vec<_>>()
    };
    assert_eq!(commands(&|_| true), ["a", "b"]);
    assert_eq!(
        commands(&|node| node.kind() != Kind::FunctionDefinition),
        ["b"]
    );
    // 途中の節から始めても、その外には出ない。
    let function = first(&tree, Kind::FunctionDefinition);
    let last = function.descendants().last().unwrap();
    assert_eq!(last.text(), "}");
}

#[test]
fn fields_name_the_roles_of_children() {
    let tree = Tree::parse("a=1 cmd x y >out\n");
    let command = first(&tree, Kind::Command);
    assert_eq!(command.child_by_field(Field::Name).unwrap().text(), "cmd");
    let arguments = command.children_by_field(Field::Argument).map(Node::text);
    assert_eq!(arguments.collect::<Vec<_>>(), ["x", "y"]);
    let assignment = first(&tree, Kind::VariableAssignment);
    let part = |field| assignment.child_by_field(field).map(Node::text);
    assert_eq!(part(Field::Name), Some("a"));
    assert_eq!(part(Field::Value), Some("1"));
    assert_eq!(part(Field::Body), None);
}

#[test]
fn positions_find_the_narrowest_node() {
    let source = "echo \"あ$name\" # note\n";
    let tree = Tree::parse(source);
    let at = |needle| tree.node_at(offset(source, needle));
    assert_eq!(at("echo").kind(), Kind::Word);
    assert_eq!(at("あ").kind(), Kind::StringContent);
    assert_eq!(at("name").kind(), Kind::VariableName);
    assert_eq!(at("$").text(), "$");
    assert_eq!(at("note").kind(), Kind::Comment);
    // 語の間の空白は、それを囲む節。
    assert_eq!(at(" \"").kind(), Kind::Command);
    let end = u32::try_from(source.len()).unwrap();
    for outside in [end, end + 1, u32::MAX] {
        assert_eq!(tree.node_at(outside).kind(), Kind::Program);
    }

    for node in tree.root().descendants() {
        let found = tree.node_covering(node.range());
        assert_eq!(found.range(), node.range());
    }
    let (start, end) = (offset(source, "echo"), offset(source, " # "));
    let covering = tree.node_covering(TextRange::new(start + 1, end));
    assert_eq!(covering.kind(), Kind::Command);
}

#[test]
fn lines_are_separated_only_by_line_feeds() {
    let tree = Tree::parse("a\r\nあ\u{2028}b\n\nc");
    assert_eq!(tree.line_count(), 4);
    let starts: Vec<_> = (0..6).map(|line| tree.line_start(line)).collect();
    assert_eq!(starts, [0, 3, 11, 12, 13, 13]);
    let lines: Vec<_> = [0, 2, 3, 10, 11, 12, 13, 99].map(|at| tree.line(at)).into();
    assert_eq!(lines, [0, 0, 1, 1, 2, 3, 3, 3]);
    let empty = Tree::parse("");
    assert_eq!((empty.line_count(), empty.line(0)), (1, 0));
    assert!(!empty.root().has_children());
}

/// 文法の誤りがあっても木はでき、誤りのない所は読める。
#[test]
fn broken_scripts_are_still_read() {
    let tree = Tree::parse("a=1\nif true; then\n  b=2\n");
    assert!(tree.is_complete() && tree.root().has_error());
    let names = declarations::all(&tree);
    let names: Vec<_> = names.iter().map(|symbol| &*symbol.name).collect();
    assert_eq!(names, ["a", "b"]);
    assert!(!first(&tree, Kind::VariableAssignment).has_error());
}

#[test]
fn sources_that_are_too_large_are_not_parsed() {
    let tree = Tree::parse("a=1\n".repeat(MAX_SOURCE / 4 + 1));
    assert!(!tree.is_complete());
    assert!(!tree.root().has_children());
    assert_eq!(tree.line(4), 1);
    assert_eq!(word_at(&tree, 0), None);
}

/// 深い入れ子でも、2 乗の時間をかけない。
#[test]
fn deeply_nested_declarations_are_found_quickly() {
    let depth = 32_000;
    let source = "(a=1; read b; ".repeat(depth) + &")".repeat(depth);
    let start = Instant::now();
    let tree = Tree::parse(source);
    assert!(tree.is_complete());
    let _ = Summary::new(&tree, "/a.sh".as_ref());
    let _ = declarations::all(&tree);
    let _ = declarations::visible(&tree, 200_000);
    let elapsed = start.elapsed();
    assert!(elapsed < Duration::from_secs(5), "{elapsed:?}");
}

/// 深い入れ子で、スタックを使い切らない。
#[test]
fn deeply_nested_scripts_do_not_overflow_the_stack() {
    for (open, close) in [
        ("(", ")"),
        ("$(", ")"),
        ("{ ", "; }"),
        ("if a; then ", "; fi"),
    ] {
        let depth = 3_000;
        let source = format!("{}read name{}\n", open.repeat(depth), close.repeat(depth));
        let work = move || {
            let tree = Tree::parse(source);
            let middle = u32::try_from(tree.source.len() / 2).unwrap();
            let _ = declarations::visible(&tree, middle);
            let _ = declarations::all(&tree);
            let _ = Summary::new(&tree, "/a.sh".as_ref());
        };
        let thread = std::thread::Builder::new().stack_size(1 << 20);
        thread.spawn(work).unwrap().join().unwrap();
    }
}

/// 書きかけのどの時点でも、落ちない。
#[test]
fn unfinished_scripts_never_panic() {
    let scripts = [
        SCRIPT,
        "read -raname x\nread -a \"n\nmapfile -t 'a' < <(x)\nread \"\" ''\nread $'a' \"a\"b\n",
        "f() { local -a x=(1 2) y; declare -g z; typeset \"$a\" b; }; : \"${A:=1}\"\n",
        "# shellcheck source=./a.sh disable=SC1-SC9 # x\nsource \"$D/a.sh\" && . \"${D}\"/b\"c\"\nload x\n",
        "case $x in a) y=1;; esac; x[1]=2; ((i++)); let a=1; function g { :; }; echo ${x[@]/a/b}\n",
    ];
    for script in scripts {
        let ends = script.char_indices().map(|(at, _)| at);
        for end in ends.chain([script.len()]) {
            for source in [&script[..end], &script[end..]] {
                let tree = Tree::parse(source);
                let _ = Summary::new(&tree, "/a.bats".as_ref());
                let _ = declarations::all(&tree);
                let length = u32::try_from(source.len()).unwrap();
                for at in [0, length / 2, length.saturating_sub(1), length] {
                    let _ = declarations::visible(&tree, at);
                    let _ = word_at(&tree, at);
                    let _ = symbol_at(&tree, at);
                }
                for node in tree.root().descendants() {
                    let _ = node.static_string();
                }
            }
        }
    }
}

#[test]
fn strings_have_values_when_nothing_is_expanded() {
    let value = |argument: &str| {
        let tree = Tree::parse(format!("cmd {argument}\n"));
        let command = first(&tree, Kind::Command);
        let argument = command.child_by_field(Field::Argument).unwrap();
        argument.static_string().map(|value| value.into_owned())
    };
    for (argument, expected) in [
        ("word", "word"),
        ("'raw  $x'", "raw  $x"),
        ("\"quoted あ\"", "quoted あ"),
        ("\"\"", ""),
        ("''", ""),
        ("a\"b\"'c'", "abc"),
    ] {
        assert_eq!(value(argument).as_deref(), Some(expected), "{argument}");
    }
    for argument in [
        "$x", "\"$x\"", "\"a$x\"", "a$x", "$(x)", "\"$(x)\"", "a\"$x\"",
    ] {
        assert_eq!(value(argument), None, "{argument}");
    }
}

#[test]
fn names_of_variables() {
    for name in ["a", "_", "A1_b"] {
        assert!(is_variable_name(name), "{name}");
    }
    for name in ["", "1a", "a-b", "あ", "a b", "a\n"] {
        assert!(!is_variable_name(name), "{name}");
    }
}

/// `command` の入力先の、書かれた文字列。
fn inputs(command: &str) -> Vec<String> {
    let tree = Tree::parse(command);
    let inputs = tree.root().descendants().filter_map(Node::input);
    let names = inputs.map(|input| {
        assert!(input.available_from >= input.range.end);
        input.range.of(&tree.source).to_owned()
    });
    names.collect()
}

#[test]
fn inputs_are_the_names_that_receive_values() {
    for command in [
        "read name",
        "read -rp \"name\" name",
        "read -a name ignored",
        "read name -a ignored",
        "read -raname ignored",
        "read -t 5 name",
        "read -- name",
        "read \"name\"",
        "read 'name'",
        "readarray -td: name <<<\"$2\"",
        "mapfile -t name < <(printf x)",
        "mapfile -n 2 -O0 -s1 -u 3 -C name -c 2 name",
        "mapfile name ignored",
    ] {
        assert_eq!(inputs(command), ["name"], "{command}");
    }
    assert_eq!(inputs("read -r one 'two' $x three"), ["one", "two"]);
    assert_eq!(inputs("while read -r a b; do :; done < f"), ["a", "b"]);
}

#[test]
fn unclear_inputs_are_not_guessed() {
    for command in [
        "read",
        "mapfile",
        "read -p name",
        "read --help name",
        "mapfile -Z name",
        "read \"$options\" name",
        "mapfile \"$destination\"",
        "echo read name",
        "read -a \"$destination\" name",
        "read -d",
        "read -p $options name",
        "mapfile -C $options name",
        "read na\"me\"",
        "read name-x",
        // 別のプロセスで読む。
        "printf x | mapfile name",
        "echo \"$(read name)\"",
        "cat <(readarray name)",
        "mapfile name &",
        "{ read name; } &",
    ] {
        assert_eq!(inputs(command), [""; 0], "{command}");
    }
}

/// tree-sitter が、大きくないソースで、時間かメモリを使い切るもの。
#[test]
fn sources_that_exhaust_the_parser_are_not_parsed() {
    let start = Instant::now();
    for (source, is_complete) in [
        ("a|".repeat(100_000), false),
        ("a|&{\n".repeat(100_000), false),
        ("a|".repeat(3_000), true),
        ("a||".repeat(20_000), true),
        ("\0".repeat(300_000), true),
        (")\r\0\\\0".repeat(50_000), true),
    ] {
        let shown: String = source.chars().take(5).collect();
        assert_eq!(Tree::parse(source).is_complete(), is_complete, "{shown:?}");
    }
    let elapsed = start.elapsed();
    assert!(elapsed < Duration::from_secs(10), "{elapsed:?}");
    // NUL は、位置をずらさない。
    let tree = Tree::parse("a=1\0\nb=2\n");
    let names = tree.root().descendants();
    let names = names.filter(|node| node.kind() == Kind::VariableName);
    assert_eq!(names.map(|name| name.start()).collect::<Vec<_>>(), [0, 5]);
}
