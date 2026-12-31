//! 構文解析。
//!
//! tree-sitter の木は、作ってすぐ、範囲だけを持つ平らな配列（[`Tree`]）に写して捨てる。tree-sitter に触るのは
//! この層だけ。tree-sitter の節は、親をたどるたびに根から降りるので、節ごとに親を調べる規則が 2 乗の計算に
//! なる。ここでは、親も兄弟も 1 回で引ける。

mod inputs;
mod kind;
mod node;

use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::ControlFlow;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub use inputs::{Input, is_variable_name};
pub use kind::{Field, Kind};
pub use node::Node;

use crate::text::TextRange;

/// 解析するソースの大きさの上限。超えたら、何もない木にする。節は、1 バイトあたり 10 バイトほどになる。
pub const MAX_SOURCE: usize = 8 << 20;

/// 解析するソースの中の、パイプ（`||` でない `|`）の数の上限。超えたら、何もない木にする。
///
/// 閉じていないパイプラインがあると、tree-sitter が数の 2 乗のメモリを使い（1 万で 0.9 GB）、その間は
/// 止められない。70 万バイトの `configure` でも、2500 ほど。
pub const MAX_PIPES: usize = 3000;

/// 解析にかけてよい時間。普通は 1 MB で 0.1 秒ほど。
const MAX_TIME: Duration = Duration::from_secs(2);

const NAMED: u8 = 1;
const BROKEN: u8 = 2;
const MISSING: u8 = 4;
const IN_SUBSHELL: u8 = 8;
const IN_OTHER_PROCESS: u8 = 16;
const IN_BACKGROUND: u8 = 32;

/// ソースと構文木。
///
/// 節は行きがけ順に並ぶので、番号は書かれた順になり、子孫は番号が続く。
pub struct Tree {
    pub source: Arc<str>,
    nodes: Box<[Data]>,
    /// 行の始まり。
    lines: Box<[u32]>,
    /// `read` などの入力先。節の番号で引く。
    inputs: HashMap<u32, Input>,
    is_complete: bool,
}

#[derive(Clone, Copy)]
struct Data {
    kind: Kind,
    field: Field,
    flags: u8,
    start: u32,
    end: u32,
    /// 根では自分。
    parent: u32,
    /// 子孫の次の番号。
    after: u32,
    /// すぐ前の兄弟。なければ自分。
    previous: u32,
    /// いちばん近い、関数の定義の祖先。なければ自分。
    function: u32,
}

impl Tree {
    /// 大きすぎるか、パイプが多すぎるか、解析に時間がかかりすぎれば、何もない木になる（[`Self::is_complete`] が偽）。
    #[must_use]
    pub fn parse(source: impl Into<Arc<str>>) -> Self {
        let source = source.into();
        let is_small = source.len() <= MAX_SOURCE && pipes(&source) <= MAX_PIPES;
        let parsed = is_small.then(|| parse(&source)).flatten();
        let is_complete = parsed.is_some();
        let mut nodes = parsed.map_or_else(empty, |tree| copy(&tree));
        surround(&mut nodes);
        let ends = source
            .bytes()
            .enumerate()
            .filter(|(_, byte)| *byte == b'\n');
        let lines = ends.map(|(at, _)| u32::try_from(at + 1).unwrap_or(u32::MAX));
        let mut tree = Self {
            lines: std::iter::once(0).chain(lines).collect(),
            source,
            nodes,
            inputs: HashMap::new(),
            is_complete,
        };
        tree.inputs = inputs::collect(&tree);
        tree
    }

    #[must_use]
    pub fn root(&self) -> Node<'_> {
        Node::new(self, 0)
    }

    /// ソース全体を解析できたか。文法の誤りは、含まない。
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.is_complete
    }

    /// `offset` の文字を含む、いちばん狭い節。どの節の文字でもなければ、それを囲む節。
    #[must_use]
    pub fn node_at(&self, offset: u32) -> Node<'_> {
        let mut node = self.root();
        loop {
            let mut children = node.children();
            match children.find(|child| child.end() > offset) {
                Some(child) if child.start() <= offset => node = child,
                _ => return node,
            }
        }
    }

    /// `range` を含む、いちばん狭い節。
    #[must_use]
    pub fn node_covering(&self, range: TextRange) -> Node<'_> {
        let mut node = self.root();
        loop {
            let mut children = node.children();
            // 端の揃う空の節で止まらないよう、始まりを越えるものを選ぶ。
            match children.find(|child| child.end() >= range.end && child.end() > range.start) {
                Some(child) if child.start() <= range.start => node = child,
                _ => return node,
            }
        }
    }

    /// `offset` のある行。0 から数え、`\n` だけで区切る。
    #[must_use]
    pub fn line(&self, offset: u32) -> u32 {
        let line = self.lines.partition_point(|start| *start <= offset);
        u32::try_from(line - 1).unwrap_or(u32::MAX)
    }

    /// 行の始まり。行がなければ、ソースの終わり。
    #[must_use]
    pub fn line_start(&self, line: u32) -> u32 {
        let start = self.lines.get(line as usize).copied();
        start.unwrap_or_else(|| u32::try_from(self.source.len()).unwrap_or(u32::MAX))
    }

    #[must_use]
    pub fn line_count(&self) -> u32 {
        u32::try_from(self.lines.len()).unwrap_or(u32::MAX)
    }
}

/// `||` でない `|` の数。
fn pipes(source: &str) -> usize {
    let runs = source.as_bytes().chunk_by(|a, b| a == b);
    runs.filter(|run| run[0] == b'|')
        .map(|run| run.len() % 2)
        .sum()
}

fn parse(source: &str) -> Option<tree_sitter::Tree> {
    let mut parser = tree_sitter::Parser::new();
    parser
        .set_language(&tree_sitter_bash::LANGUAGE.into())
        .expect("the grammar matches the library");
    let deadline = Instant::now() + MAX_TIME;
    let mut check = |_: &tree_sitter::ParseState| {
        if Instant::now() < deadline {
            ControlFlow::Continue(())
        } else {
            ControlFlow::Break(())
        }
    };
    let options = tree_sitter::ParseOptions::new().progress_callback(&mut check);
    // 文法の C のコードは、NUL の続く所を 1 バイトずつ、終わりまで見直す。Bash も NUL を読み飛ばす。
    let mut bytes = Cow::from(source.as_bytes());
    if bytes.contains(&0) {
        for byte in bytes.to_mut().iter_mut().filter(|byte| **byte == 0) {
            *byte = b' ';
        }
    }
    let mut read = |at: usize, _| bytes.get(at..).unwrap_or_default();
    parser.parse_with_options(&mut read, None, Some(options))
}

/// 根だけの木。
fn empty() -> Box<[Data]> {
    Box::new([Data {
        kind: Kind::Program,
        field: Field::Other,
        flags: NAMED,
        start: 0,
        end: 0,
        parent: 0,
        after: 1,
        previous: 0,
        function: 0,
    }])
}

/// 深く入れ子になったソースでもスタックを使わないよう、再帰しない。
fn copy(tree: &tree_sitter::Tree) -> Box<[Data]> {
    let names = &*kind::NAMES;
    let mut nodes: Vec<Data> = Vec::new();
    let mut cursor = tree.walk();
    let mut parents: Vec<u32> = Vec::new();
    // いまの節の、すぐ前の兄弟。
    let mut previous = None;
    let count = |nodes: &Vec<Data>| u32::try_from(nodes.len()).unwrap_or(u32::MAX);
    loop {
        let node = cursor.node();
        let id = count(&nodes);
        let flag = |is_set, flag| if is_set { flag } else { 0 };
        nodes.push(Data {
            kind: names.kind(node.kind_id()),
            field: names.field(cursor.field_id().map(std::num::NonZero::get)),
            flags: flag(node.is_named(), NAMED)
                | flag(node.has_error(), BROKEN)
                | flag(node.is_missing(), MISSING),
            start: u32::try_from(node.start_byte()).unwrap_or(u32::MAX),
            end: u32::try_from(node.end_byte()).unwrap_or(u32::MAX),
            parent: parents.last().copied().unwrap_or(id),
            after: id + 1,
            previous: previous.unwrap_or(id),
            function: id,
        });
        if cursor.goto_first_child() {
            parents.push(id);
            previous = None;
            continue;
        }
        previous = Some(id);
        while !cursor.goto_next_sibling() {
            let Some(parent) = parents.pop() else {
                return nodes.into();
            };
            cursor.goto_parent();
            nodes[parent as usize].after = count(&nodes);
            previous = Some(parent);
        }
    }
}

/// 節ごとに、それを囲むものを書く。節ごとに祖先をたどると、深い入れ子で 2 乗の計算になる。
fn surround(nodes: &mut [Data]) {
    // 親は、必ず子より先にある。
    for id in 1..nodes.len() {
        let node = nodes[id];
        let parent = nodes[node.parent as usize];
        let is_top = parent.function == node.parent;
        if parent.kind == Kind::FunctionDefinition {
            nodes[id].function = node.parent;
        } else if !is_top {
            nodes[id].function = parent.function;
        }
        let around = match parent.kind {
            Kind::Subshell => IN_SUBSHELL,
            Kind::Pipeline | Kind::CommandSubstitution | Kind::ProcessSubstitution => {
                IN_OTHER_PROCESS
            }
            _ => 0,
        };
        let is_last = node.after >= parent.after;
        let is_background = !is_last && nodes[node.after as usize].kind == Kind::Ampersand;
        let inherited = parent.flags & (IN_SUBSHELL | IN_OTHER_PROCESS | IN_BACKGROUND);
        nodes[id].flags |= inherited | around | if is_background { IN_BACKGROUND } else { 0 };
    }
}
