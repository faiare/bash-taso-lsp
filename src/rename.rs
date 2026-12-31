// Ported from bash-language-server (MIT, Copyright (c) 2018 Mads Hartmann): server/src/analyser.ts, server/src/util/declarations.ts, server/src/server.ts @ e80ae931e3c85188594d8c2600036d62d3dec245
//! 名前の変更。
//!
//! 元の宣言（最後のものではなく、初めのもの）を探し、それの見える範囲の、同じ名前を変える。範囲は、関数の
//! 中だけの変数ならその関数、サブシェルの中のものならそのサブシェル、ほかは、宣言のあるファイルと、それを
//! `source` するファイル。
//!
//! 本家は前後と内外を行で比べるので、1 行に並べて書くと間違える。ここでは、すべて文字の位置で比べる。

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::completion::RESERVED_WORDS;
use crate::declarations::SymbolKind;
use crate::declarations::locals::locals;
use crate::locale::{Locale, localized};
use crate::origin::{Origin, Pointed, symbol_at};
use crate::references::{Found, search, tree_with};
use crate::syntax::{Field, Kind, Node, Tree, is_variable_name};
use crate::text::TextRange;

/// 新しい名前が使えない理由。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    VariableName,
    FunctionName,
}

impl Refusal {
    /// 利用者に見せる文。
    #[must_use]
    pub fn text(self, locale: Locale) -> String {
        match self {
            Self::VariableName => localized!(
                locale,
                "Invalid variable name given.",
                "変数の名前として正しくない"
            ),
            Self::FunctionName => localized!(
                locale,
                "Invalid function name given.",
                "関数の名前として正しくない"
            ),
        }
    }
}

/// `offset` の、名前を変えられるもの。`$1` や `$_` などは変えられない。
///
/// `coproc` や `time` は、文法がコマンドの名前として読むが、変えると別のコードになる。
#[must_use]
pub fn target(tree: &Tree, offset: u32) -> Option<Pointed<'_>> {
    symbol_at(tree, offset).filter(|pointed| match pointed.kind {
        SymbolKind::Function => {
            !RESERVED_WORDS.contains(&pointed.word) && !is_delimiter(&tree.source, pointed.word)
        }
        SymbolKind::Variable => is_renamable(pointed.word),
    })
}

/// `word` を、here-document の区切りに使っているか。
///
/// コマンドのない here-document（`{ <<EOF`）は、文法が読めず、終わりの `EOF` をコマンドとする。それを変えると、
/// here-document が閉じなくなる。
fn is_delimiter(source: &str, word: &str) -> bool {
    source.match_indices("<<").any(|(at, mark)| {
        let rest = &source[at + mark.len()..];
        let rest = rest.strip_prefix('-').unwrap_or(rest);
        let rest = rest.trim_start_matches([' ', '\t', '\'', '"', '\\']);
        rest.strip_prefix(word).is_some_and(|after| {
            !after.starts_with(|next: char| next.is_alphanumeric() || next == '_')
        })
    })
}

fn is_renamable(variable: &str) -> bool {
    variable != "_" && is_variable_name(variable)
}

/// 書いたままで 1 つの語になる名前か。本家は `$` だけを断るが、空白や `;` を入れると、別のコードになる。
fn is_function_name(name: &str) -> bool {
    let is_special = |letter: char| {
        letter.is_whitespace() || letter.is_control() || "$`\"'\\()<>|&;*?[]=".contains(letter)
    };
    !name.is_empty()
        && !name.starts_with(['#', '~'])
        && !name.contains(is_special)
        && !RESERVED_WORDS.contains(&name)
}

/// `new` を、`kind` のものの名前にできるか。
///
/// # Errors
///
/// できないとき。
pub fn check(kind: SymbolKind, new: &str) -> Result<(), Refusal> {
    match kind {
        SymbolKind::Variable if !is_renamable(new) => Err(Refusal::VariableName),
        SymbolKind::Function if !is_function_name(new) => Err(Refusal::FunctionName),
        _ => Ok(()),
    }
}

/// `offset` の `pointed` の名前を変えるときに、変える所。取り消されたら `None`。
#[must_use]
pub fn rename(
    origin: &Origin,
    pointed: Pointed,
    offset: u32,
    cancelled: &AtomicBool,
) -> Option<Vec<Found>> {
    let Pointed { word, kind, .. } = pointed;
    let within = |scope: Scope| {
        let ranges = occurrences(origin.tree, word, kind, scope);
        let found = (!ranges.is_empty()).then(|| Found {
            path: origin.path.into(),
            source: origin.tree.source.clone(),
            ranges,
        });
        Some(found.into_iter().collect())
    };
    let node = origin.tree.node_at(offset);
    // 引用符の中では、入力先は親。
    let input = node.parent().filter(|parent| parent.input().is_some());
    let name = input.unwrap_or(node);
    let asked = Asked {
        word,
        kind,
        offset: Some(offset),
        reads_at: if is_declared(name) {
            settled(name)
        } else {
            offset
        },
    };
    let variables = Variables::new(origin.tree);
    if let Some((start, scope)) = declared_around(origin.tree, asked, &variables) {
        return within(Scope {
            start: Some(start),
            base: Some(scope),
        });
    }
    let Some((declaring, start)) = declared_in_files(origin, asked, &variables, cancelled)? else {
        return within(Scope::default());
    };
    let everywhere = |tree: &Tree| occurrences(tree, word, kind, Scope::default());
    let mut found = search(origin, vec![declaring.clone()], word, cancelled, |tree| {
        let start = Some(start);
        occurrences(tree, word, kind, Scope { start, base: None })
    })?;
    let linked = origin.index.linked(&declaring, origin.everything);
    found.extend(search(origin, linked, word, cancelled, everywhere)?);
    Some(found)
}

/// 宣言を探すもの。
#[derive(Clone, Copy)]
struct Asked<'a> {
    word: &'a str,
    kind: SymbolKind,
    /// 尋ねられた位置。ほかのファイルを探すときは `None`。
    offset: Option<u32>,
    /// 尋ねられた位置の変数の値が決まる位置。`read a a` の後ろの `a` では、命令の終わり。
    reads_at: u32,
}

impl Asked<'_> {
    fn names(self, node: Node) -> bool {
        node.name_range().of(&node.tree().source) == self.word
    }

    /// `node` が、尋ねられた位置より後ろに始まるか。
    fn is_after(self, node: Node) -> bool {
        self.offset.is_some_and(|offset| node.start() > offset)
    }

    /// 尋ねられた位置の名前が、変数の宣言 `name` のものでありうるか。
    ///
    /// `a=$a` の `$a` は、この代入より前の `a`。
    fn can_mean(self, name: Node) -> bool {
        self.offset.is_none_or(|offset| {
            let range = name.name_range();
            range.touches(offset) || (range.start < offset && settled(name) <= self.reads_at)
        })
    }
}

/// 変数 `name` を宣言する、代入か `declare` など。`declare` の引数は、すべて展開してから代入される。
fn statement(name: Node<'_>) -> Option<Node<'_>> {
    let mut parent = name.parent()?;
    if parent.kind() == Kind::Subscript && parent.child_by_field(Field::Name) == Some(name) {
        parent = parent.parent()?;
    }
    if parent.kind() == Kind::VariableAssignment {
        let command = parent.parent();
        let command = command.filter(|command| command.kind() == Kind::DeclarationCommand);
        return Some(command.unwrap_or(parent));
    }
    (parent.kind() == Kind::DeclarationCommand).then_some(parent)
}

/// 変数の名前 `name` が、代入や `read` の行き先か。
fn is_declared(name: Node) -> bool {
    name.input().is_some() || statement(name).is_some()
}

/// 変数の宣言 `name` の値が、使えるようになる位置。
fn settled(name: Node) -> u32 {
    match name.input() {
        Some(input) => input.available_from,
        None => statement(name).unwrap_or(name).end(),
    }
}

/// 関数 `node` の本体。`(…)` のものは、サブシェルとして扱うので除く。
fn body(node: Node<'_>) -> Option<Node<'_>> {
    if node.kind() != Kind::FunctionDefinition {
        return None;
    }
    let body = node.child_by_field(Field::Body);
    body.filter(|body| body.kind() == Kind::CompoundStatement)
}

fn is_scope(node: Node) -> bool {
    node.kind() == Kind::Subshell || body(node).is_some()
}

/// 尋ねられた位置を囲む関数とサブシェルの、内側から順に探した宣言の、名前の位置とスコープ。
fn declared_around<'t>(
    tree: &'t Tree,
    asked: Asked,
    variables: &Variables<'t>,
) -> Option<(u32, Node<'t>)> {
    let scopes = tree.node_at(asked.offset?).ancestors();
    for scope in scopes.filter(|node| is_scope(*node)) {
        let declared = if scope.kind() == Kind::Subshell {
            // `${a:=1}` は、もう値があれば何もしないので、外のものかもしれない。
            let declared = declared_globally(scope, asked, variables);
            declared.filter(|declared| !declared.is_tentative)
        } else if asked.kind == SymbolKind::Variable {
            declared_locally(body(scope)?, asked)
        } else {
            None
        };
        if let Some(declared) = declared {
            return Some((declared.name.name_range().start, scope));
        }
    }
    None
}

/// `source` される側から順に探した宣言の、ファイルと名前の位置。取り消されたら `None`。
fn declared_in_files(
    origin: &Origin,
    asked: Asked,
    variables: &Variables,
    cancelled: &AtomicBool,
) -> Option<Option<(Arc<Path>, u32)>> {
    let paths = origin
        .index
        .reachable_in_order(origin.path, origin.everything);
    for path in paths {
        if cancelled.load(Ordering::Relaxed) {
            return None;
        }
        let start = |declared: Declared| declared.name.name_range().start;
        let start = if *path == *origin.path {
            declared_globally(origin.tree.root(), asked, variables).map(start)
        } else {
            let anywhere = Asked {
                offset: None,
                ..asked
            };
            tree_with(origin, &path, asked.word).and_then(|tree| {
                let variables = Variables::new(&tree);
                declared_globally(tree.root(), anywhere, &variables).map(start)
            })
        };
        if let Some(start) = start {
            return Some(Some((path, start)));
        }
    }
    Some(None)
}

struct Declared<'t> {
    name: Node<'t>,
    /// サブシェルの中の `${a:=1}`。
    is_tentative: bool,
}

/// 節ごとに中を探すと 2 乗の時間がかかるので、先に集めた、変数の名前と `:=`。書かれた順。
struct Variables<'t> {
    names: Vec<Node<'t>>,
    defaults: Vec<u32>,
}

impl<'t> Variables<'t> {
    fn new(tree: &'t Tree) -> Self {
        let names = tree.root().descendants();
        let defaults = tree.source.match_indices(":=");
        Self {
            names: names
                .filter(|node| node.kind() == Kind::VariableName)
                .collect(),
            defaults: defaults.map(|(at, _)| TextRange::at(at, 0).start).collect(),
        }
    }

    /// `node` の中の、初めの変数の名前。
    fn first_in(&self, node: Node) -> Option<Node<'t>> {
        let place = self.names.partition_point(|name| name.id() < node.id());
        let first = self.names.get(place).copied();
        first.filter(|name| name.is_within(node))
    }

    /// `node` の中に `:=` があるか。
    fn has_default(&self, node: Node) -> bool {
        let place = self.defaults.partition_point(|at| *at < node.start());
        self.defaults.get(place).is_some_and(|at| *at < node.end())
    }
}

/// `base`（サブシェルか、ファイル全体）の、尋ねられた位置までに始まる、初めの宣言。
fn declared_globally<'t>(
    base: Node<'t>,
    asked: Asked,
    variables: &Variables<'t>,
) -> Option<Declared<'t>> {
    let is_subshell = base.kind() == Kind::Subshell;
    let mut found: Option<Declared> = None;
    // 関数の中だけの宣言があった関数の終わり。その後ろの代入も、その関数だけのもの。
    let mut hidden_until = 0;
    let visit = |node: Node<'t>| {
        let is_found = found.as_ref().is_some_and(|found| !found.is_tentative);
        if is_found
            || asked.is_after(node)
            || node.start() < hidden_until
            || (node.kind() == Kind::Subshell && node != base)
        {
            return false;
        }
        let certain = |name| Declared {
            name,
            is_tentative: false,
        };
        if asked.kind == SymbolKind::Function {
            let name = node
                .first_named_child()
                .filter(|name| node.kind() == Kind::FunctionDefinition && asked.names(*name));
            let is_declared = name.is_some();
            found = name.map(certain).or(found.take());
            return !is_declared;
        }
        if node.kind() == Kind::DeclarationCommand {
            let mut names = node.walk(|node| !node.is_expansion());
            let name = names.find(|name| {
                name.kind() == Kind::VariableName && asked.names(*name) && asked.can_mean(*name)
            });
            let Some(name) = name else {
                return false;
            };
            let function = node.ancestor(&[Kind::FunctionDefinition]);
            let function = function.filter(|function| {
                // `base` より外の関数の中だけの変数は、`base` の中ではただの変数。
                body(*function).is_some() && (!is_subshell || function.is_within(base))
            });
            match function.filter(|_| locals(node).contains(&name)) {
                Some(function) => hidden_until = function.end(),
                None => found = Some(certain(name)),
            }
            return false;
        }
        let is_default = node.kind() == Kind::Command && variables.has_default(node);
        if is_default || node.is(&[Kind::VariableAssignment, Kind::ForStatement]) {
            let name = variables.first_in(node);
            let name = name.filter(|name| asked.names(*name) && asked.can_mean(*name));
            let is_declared = name.is_some();
            let declared = name.map(|name| Declared {
                name,
                is_tentative: is_subshell && is_default,
            });
            found = declared.or(found.take());
            return !is_declared;
        }
        if node.input().is_some() && asked.names(node) && asked.can_mean(node) {
            found = Some(certain(node));
            return false;
        }
        true
    };
    base.walk(visit).for_each(drop);
    found
}

/// 関数の本体 `base` の、尋ねられた位置までに始まる、その関数だけの変数の初めの宣言。
fn declared_locally<'t>(base: Node<'t>, asked: Asked) -> Option<Declared<'t>> {
    let nodes = base.walk(|node| {
        !asked.is_after(node)
            && !node.is(&[
                Kind::DeclarationCommand,
                Kind::FunctionDefinition,
                Kind::Subshell,
            ])
    });
    nodes
        .take_while(|node| !asked.is_after(*node))
        .filter(|node| node.kind() == Kind::DeclarationCommand)
        .flat_map(locals)
        .find(|name| asked.names(*name) && asked.can_mean(*name))
        .map(|name| Declared {
            name,
            is_tentative: false,
        })
}

/// 名前を変える範囲。
#[derive(Clone, Copy, Default)]
struct Scope<'t> {
    /// 元の宣言の位置。前にあるものは変えない。
    start: Option<u32>,
    /// なければ、ファイル全体。
    base: Option<Node<'t>>,
}

/// 内側のスコープだけの、同じ名前の変数か関数。
struct Hidden {
    /// `(a=$a)` の `$a` は、まだ外のもの。
    from: u32,
    until: u32,
}

/// `scope` の中の、`kind` の `word`。内側のスコープだけのものは除く。
fn occurrences(tree: &Tree, word: &str, kind: SymbolKind, scope: Scope) -> Vec<TextRange> {
    let asked = Asked {
        word,
        kind,
        offset: None,
        reads_at: 0,
    };
    let base = scope.base.unwrap_or_else(|| tree.root());
    let start = scope.start.unwrap_or(0);
    let is_variable = kind == SymbolKind::Variable;
    let mut scopes: Vec<Node> = Vec::new();
    let mut hidden: Vec<Hidden> = Vec::new();
    // 命令の番号と、それが宣言する、その関数だけの変数。1 つの命令に多く並ぶと、名前ごとに調べては遅い。
    let mut known: HashMap<u32, HashSet<u32>> = HashMap::new();
    // 元の宣言が `a=$a` なら、`$a` は別のもの。
    let mut excluded_until = 0;
    let mut found = Vec::new();
    for node in base.walk(|node| node.end() > start) {
        while scopes.last().is_some_and(|inner| !node.is_within(*inner)) {
            scopes.pop();
        }
        let inner = scopes.last().copied().filter(|inner| *inner != base);
        let opens = if is_variable {
            is_scope(node)
        } else {
            node.kind() == Kind::Subshell
        };
        if opens {
            scopes.push(node);
        }
        let name = match kind {
            SymbolKind::Variable => {
                let is_name = node.kind() == Kind::VariableName || node.input().is_some();
                is_name.then_some(node)
            }
            SymbolKind::Function => match node.kind() {
                Kind::FunctionDefinition => node.first_named_child(),
                Kind::CommandName => Some(node),
                _ => None,
            },
        };
        let Some(name) = name.filter(|name| name.end() > start && asked.names(*name)) else {
            continue;
        };
        let range = name.name_range();
        if is_variable && scope.start == Some(range.start) {
            excluded_until = settled(name);
            found.push(range);
            continue;
        }
        // `read a a` のように、同じ命令がもう一度宣言するものは、同じもの。
        let is_same = || is_declared(name) && settled(name) == excluded_until;
        if range.start < excluded_until && !is_same() {
            continue;
        }
        let Some(inner) = inner else {
            found.push(range);
            continue;
        };
        while hidden
            .last()
            .is_some_and(|hidden| hidden.until <= range.start)
        {
            hidden.pop();
        }
        if hidden
            .last()
            .is_some_and(|hidden| hidden.from <= range.start)
        {
            continue;
        }
        let from = match kind {
            SymbolKind::Variable => is_local(name, inner, &mut known).then(|| settled(name)),
            SymbolKind::Function => (node.kind() == Kind::FunctionDefinition).then_some(0),
        };
        match from {
            Some(from) => hidden.push(Hidden {
                from,
                until: inner.end(),
            }),
            None => found.push(range),
        }
    }
    found
}

/// 変数の名前 `name` が、それを囲む `scope` だけの変数の宣言か。
///
/// `known` は、命令ごとの [`locals`] の控え。
fn is_local(name: Node, scope: Node, known: &mut HashMap<u32, HashSet<u32>>) -> bool {
    if scope.kind() == Kind::Subshell {
        return is_declared(name);
    }
    statement(name).is_some_and(|statement| {
        let declared = known
            .entry(statement.id())
            .or_insert_with(|| locals(statement).into_iter().map(Node::id).collect());
        declared.contains(&name.id())
    })
}
