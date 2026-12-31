// Ported from bash-language-server (MIT, Copyright (c) 2018 Mads Hartmann): server/src/util/declarations.ts @ e80ae931e3c85188594d8c2600036d62d3dec245
//! 変数と関数の宣言の見つけ方。
//!
//! Bash の動きを、流れを追わずに近似する。改名での、元の宣言の探し方は [`crate::rename`] にある。

pub mod locals;

use std::collections::{HashMap, HashSet};

use crate::syntax::{Kind, Node, Tree};
use crate::text::TextRange;
use locals::{locals, unconditional_locals};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SymbolKind {
    Variable,
    Function,
}

/// 囲む関数の名前の、控える長さの上限。長い名前を、中の宣言ごとに写すと、メモリを使い切る。
const MAX_CONTAINER: usize = 256;

/// 名前とみなす `a[…]` の長さの上限。添字の中の代入の添字の中の…と続くと、名前の長さの和が 2 乗になる。
const MAX_SUBSCRIPT: usize = 1024;

/// 宣言された変数か関数。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    pub name: Box<str>,
    pub kind: SymbolKind,
    /// 代入や定義の全体。名前だけの宣言では、名前。
    pub range: TextRange,
    /// `range` の中の、名前。
    pub name_range: TextRange,
    /// `range` の始まりの行。
    pub line: u32,
    /// 宣言を囲む関数の名前。長ければ、初めだけ。
    pub container: Option<Box<str>>,
}

impl Symbol {
    /// 名前だけの、変数の宣言。
    fn named(node: Node) -> Self {
        let range = node.name_range();
        let tree = node.tree();
        Self {
            name: range.of(&tree.source).into(),
            kind: SymbolKind::Variable,
            range,
            name_range: range,
            line: tree.line(range.start),
            container: None,
        }
    }

    /// 代入か、関数の定義。
    fn defined(node: Node) -> Option<Self> {
        let named = node.first_named_child()?;
        if named.kind() == Kind::Subscript && named.text().len() > MAX_SUBSCRIPT {
            return None;
        }
        // 変数にならない名前（`é=1`）。
        if named.kind() == Kind::Word && node.kind() == Kind::VariableAssignment {
            return None;
        }
        let container = node.function().and_then(Node::first_named_child);
        Some(Self {
            name: named.text().into(),
            kind: if node.kind() == Kind::FunctionDefinition {
                SymbolKind::Function
            } else {
                SymbolKind::Variable
            },
            range: node.range(),
            name_range: named.range(),
            line: node.line(),
            container: container.map(|name| {
                let name = name.text();
                name[..name.floor_char_boundary(MAX_CONTAINER)].into()
            }),
        })
    }

    /// `node` そのものが表す宣言。
    fn of(node: Node) -> Option<Self> {
        if node.input().is_some() {
            return Some(Self::named(node));
        }
        if node.is_definition() {
            return Self::defined(node);
        }
        default_value(node).map(Self::named)
    }
}

/// `: "${A:=1}"` のように、既定の値を入れるためだけの命令の、変数の名前。
fn default_value(command: Node) -> Option<Node> {
    if command.kind() != Kind::Command || !command.text().starts_with(": ") {
        return None;
    }
    let string = child_of(command, Kind::String)?;
    child_of(child_of(string, Kind::Expansion)?, Kind::VariableName)
}

/// 名前ごとの宣言。名前は、初めに現れた順に並ぶ。
#[derive(Default)]
struct ByName {
    symbols: Vec<Vec<Symbol>>,
    places: HashMap<Box<str>, usize>,
}

impl ByName {
    fn push(&mut self, symbol: Symbol) {
        if let Some(place) = self.places.get(&symbol.name) {
            self.symbols[*place].push(symbol);
        } else {
            self.places.insert(symbol.name.clone(), self.symbols.len());
            self.symbols.push(vec![symbol]);
        }
    }
}

/// `source` すると使えるようになる宣言。同じ名前では、最後のもの。
///
/// 流れを追わないので、`if` と関数の中のものは含まない。
#[must_use]
pub fn global(tree: &Tree) -> Vec<Symbol> {
    let mut found = ByName::default();
    let is_leaf = |node: Node| node.is(&[Kind::IfStatement, Kind::FunctionDefinition]);
    for node in tree.root().walk(|node| !is_leaf(node)) {
        if node.input().is_some() && node.is_in_subshell() {
            continue;
        }
        if let Some(symbol) = Symbol::of(node) {
            found.push(symbol);
        }
    }
    let last = found.symbols.into_iter().filter_map(|mut same| same.pop());
    last.collect()
}

/// ファイルの中のすべての宣言。変数は、関数ごとに初めのものだけ。
#[must_use]
pub fn all(tree: &Tree) -> Vec<Symbol> {
    let mut seen: HashSet<(Option<u32>, &str)> = HashSet::new();
    let mut found = Vec::new();
    for node in tree.root().descendants() {
        let Some(symbol) = Symbol::of(node) else {
            continue;
        };
        if symbol.kind == SymbolKind::Variable {
            let function = node.function();
            let name = symbol.name_range.of(&tree.source);
            if !seen.insert((function.map(Node::id), name)) {
                continue;
            }
        }
        found.push(symbol);
    }
    found
}

/// `offset` で使える、ファイルの中の宣言。名前ごとに 1 つ。
#[must_use]
pub fn visible(tree: &Tree, offset: u32) -> Vec<Symbol> {
    let node = tree.node_at(offset);
    let line = tree.line(offset);
    // 関数の本体からは、後で定義する関数も呼べる。
    let calls_later = node.kind() == Kind::Word
        && node.parent().map(Node::kind) == Some(Kind::CommandName)
        && node.function().is_some();
    let mut found = Vec::new();
    for same in around(node).symbols {
        let mut closest: Option<Symbol> = None;
        let mut following: Option<Symbol> = None;
        for symbol in same {
            let is_later = symbol.line > line
                || (symbol.kind == SymbolKind::Variable
                    && symbol.line == line
                    && symbol.range.start > offset);
            if is_later {
                if symbol.kind == SymbolKind::Function
                    && symbol.container.is_none()
                    && calls_later
                    && following
                        .as_ref()
                        .is_none_or(|next| symbol.line < next.line)
                {
                    following = Some(symbol);
                }
            } else if closest.as_ref().is_none_or(|last| symbol.line > last.line) {
                closest = Some(symbol);
            }
        }
        found.extend(closest.or(following));
    }
    found
}

/// `node` を囲む範囲のすべての宣言と、関数の中で代入される、ファイル全体の変数。
fn around(node: Node) -> ByName {
    let mut found = ByName::default();
    for scope in std::iter::once(node).chain(node.ancestors()) {
        for child in scope.children() {
            if child.kind() == Kind::Command {
                let inputs = child.children().filter(|node| node.input().is_some());
                inputs.for_each(|input| found.push(Symbol::named(input)));
            }
            match child.kind() {
                Kind::DeclarationCommand => {
                    let locals = locals(child);
                    if locals.is_empty() {
                        let mut children = child.children();
                        let assigned =
                            children.find(|child| child.kind() == Kind::VariableAssignment);
                        assigned
                            .and_then(Symbol::defined)
                            .into_iter()
                            .for_each(|symbol| found.push(symbol));
                    }
                    for local in locals {
                        let assignment = local
                            .parent()
                            .filter(|parent| parent.kind() == Kind::VariableAssignment);
                        let symbol = assignment.and_then(Symbol::defined);
                        found.push(symbol.unwrap_or_else(|| Symbol::named(local)));
                    }
                }
                Kind::ForStatement => {
                    let variable = child.children().nth(1);
                    let variable = variable.filter(|node| node.kind() == Kind::VariableName);
                    if let Some(variable) = variable {
                        found.push(Symbol::named(variable));
                    }
                }
                _ => {
                    if let Some(symbol) = Symbol::of(child) {
                        found.push(symbol);
                    }
                }
            }
        }
    }
    let known: HashSet<Box<str>> = found.places.keys().cloned().collect();
    let assigned = assigned_globals(node.tree()).symbols.into_iter().flatten();
    for symbol in assigned.filter(|symbol| !known.contains(&symbol.name)) {
        found.push(symbol);
    }
    found
}

/// どこかで代入される、ファイル全体の変数。
fn assigned_globals(tree: &Tree) -> ByName {
    let mut found = ByName::default();
    let mut locals_of: HashMap<u32, HashMap<&str, u32>> = HashMap::new();
    for node in tree.root().descendants() {
        let is_input = node.input().is_some();
        let is_assigned = is_input || node.kind() == Kind::VariableAssignment;
        let parent = node.parent().map(Node::kind);
        if !is_assigned || parent == Some(Kind::DeclarationCommand) {
            continue;
        }
        // 別のプロセスで読んだ値は、残らない。
        if is_input && (node.is_in_subshell() || node.is_in_other_process()) {
            continue;
        }
        let Some(symbol) = Symbol::of(node) else {
            continue;
        };
        if let Some((function, body)) = node
            .function()
            .and_then(|function| Some((function, function.last_named_child()?)))
        {
            let locals = locals_of
                .entry(function.id())
                .or_insert_with(|| unconditional_locals(body));
            let from = locals.get(&*symbol.name);
            if from.is_some_and(|from| *from <= node.start()) {
                continue;
            }
        }
        found.push(symbol);
    }
    found
}

fn child_of(node: Node<'_>, kind: Kind) -> Option<Node<'_>> {
    node.named_children().find(|child| child.kind() == kind)
}
