// Ported from bash-language-server (MIT, Copyright (c) 2018 Mads Hartmann): server/src/util/tree-sitter.ts @ e80ae931e3c85188594d8c2600036d62d3dec245
//! 構文木の節と、そのたどり方。

use std::borrow::Cow;

use super::{
    BROKEN, Data, Field, IN_BACKGROUND, IN_OTHER_PROCESS, IN_SUBSHELL, Input, Kind, MISSING, NAMED,
    Tree,
};
use crate::text::TextRange;

/// [`Tree`] の節。写しても軽い。
#[derive(Clone, Copy)]
pub struct Node<'t> {
    tree: &'t Tree,
    id: u32,
}

/// 同じ木の、同じ節か。違う木の節どうしは比べない。
impl PartialEq for Node<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for Node<'_> {}

impl<'t> Node<'t> {
    pub(super) fn new(tree: &'t Tree, id: u32) -> Self {
        Self { tree, id }
    }

    fn data(self) -> &'t Data {
        &self.tree.nodes[self.id as usize]
    }

    #[must_use]
    pub fn tree(self) -> &'t Tree {
        self.tree
    }

    /// 木の中で決まった番号。書かれた順。
    #[must_use]
    pub fn id(self) -> u32 {
        self.id
    }

    #[must_use]
    pub fn kind(self) -> Kind {
        self.data().kind
    }

    /// `kinds` のどれかか。
    #[must_use]
    pub fn is(self, kinds: &[Kind]) -> bool {
        kinds.contains(&self.kind())
    }

    #[must_use]
    pub fn field(self) -> Field {
        self.data().field
    }

    #[must_use]
    pub fn start(self) -> u32 {
        self.data().start
    }

    #[must_use]
    pub fn end(self) -> u32 {
        self.data().end
    }

    #[must_use]
    pub fn range(self) -> TextRange {
        TextRange::new(self.start(), self.end())
    }

    /// 始まりの行。
    #[must_use]
    pub fn line(self) -> u32 {
        self.tree.line(self.start())
    }

    /// 終わりの行。改行で終わる節では、次の行。
    #[must_use]
    pub fn end_line(self) -> u32 {
        self.tree.line(self.end())
    }

    #[must_use]
    pub fn text(self) -> &'t str {
        self.range().of(&self.tree.source)
    }

    /// 記号でない、名前の付いた節か。
    #[must_use]
    pub fn is_named(self) -> bool {
        self.data().flags & NAMED != 0
    }

    /// 自分か子孫に、文法の誤りがあるか。
    #[must_use]
    pub fn has_error(self) -> bool {
        self.data().flags & BROKEN != 0
    }

    /// ソースにはなく、解析器が補ったものか。
    #[must_use]
    pub fn is_missing(self) -> bool {
        self.data().flags & MISSING != 0
    }

    #[must_use]
    pub fn parent(self) -> Option<Self> {
        let parent = self.data().parent;
        (parent != self.id).then(|| Self::new(self.tree, parent))
    }

    /// 内側から順の祖先。自分は含まない。
    pub fn ancestors(self) -> impl Iterator<Item = Self> + use<'t> {
        std::iter::successors(self.parent(), |node| node.parent())
    }

    /// いちばん近い、`kinds` のどれかの祖先。
    #[must_use]
    pub fn ancestor(self, kinds: &[Kind]) -> Option<Self> {
        self.ancestors().find(|node| node.is(kinds))
    }

    /// いちばん近い、関数の定義の祖先。
    #[must_use]
    pub fn function(self) -> Option<Self> {
        let function = self.data().function;
        (function != self.id).then(|| Self::new(self.tree, function))
    }

    /// サブシェル `( … )` の中か。
    #[must_use]
    pub fn is_in_subshell(self) -> bool {
        self.data().flags & IN_SUBSHELL != 0
    }

    /// パイプラインや、コマンドとプロセスの置き換えの中か。
    #[must_use]
    pub fn is_in_other_process(self) -> bool {
        self.data().flags & IN_OTHER_PROCESS != 0
    }

    /// 自分か祖先のすぐ後ろに、`&` があるか。
    #[must_use]
    pub fn is_in_background(self) -> bool {
        self.data().flags & IN_BACKGROUND != 0
    }

    pub fn children(self) -> impl Iterator<Item = Self> + Clone + use<'t> {
        let first = self.first_child();
        std::iter::successors(first, |child| child.next_sibling())
    }

    pub fn named_children(self) -> impl Iterator<Item = Self> + Clone + use<'t> {
        self.children().filter(|child| child.is_named())
    }

    /// 役割が `field` の子。
    pub fn children_by_field(self, field: Field) -> impl Iterator<Item = Self> + Clone + use<'t> {
        self.children().filter(move |child| child.field() == field)
    }

    #[must_use]
    pub fn child_by_field(self, field: Field) -> Option<Self> {
        self.children_by_field(field).next()
    }

    #[must_use]
    pub fn has_children(self) -> bool {
        self.data().after > self.id + 1
    }

    #[must_use]
    pub fn first_child(self) -> Option<Self> {
        self.has_children()
            .then(|| Self::new(self.tree, self.id + 1))
    }

    #[must_use]
    pub fn last_child(self) -> Option<Self> {
        self.children().last()
    }

    #[must_use]
    pub fn first_named_child(self) -> Option<Self> {
        self.named_children().next()
    }

    #[must_use]
    pub fn last_named_child(self) -> Option<Self> {
        self.named_children().last()
    }

    #[must_use]
    pub fn next_sibling(self) -> Option<Self> {
        let next = self.data().after;
        let parent = self.parent()?;
        (next < parent.data().after).then(|| Self::new(self.tree, next))
    }

    #[must_use]
    pub fn previous_sibling(self) -> Option<Self> {
        let previous = self.data().previous;
        (previous != self.id).then(|| Self::new(self.tree, previous))
    }

    #[must_use]
    pub fn previous_named_sibling(self) -> Option<Self> {
        let mut before =
            std::iter::successors(self.previous_sibling(), |node| node.previous_sibling());
        before.find(|node| node.is_named())
    }

    /// 自分と、書かれた順のすべての子孫。
    pub fn descendants(self) -> impl Iterator<Item = Self> + Clone + use<'t> {
        self.walk(|_| true)
    }

    /// 自分と、書かれた順の子孫。`enters` が偽を返した節の中は見ない（その節そのものは返す）。
    pub fn walk<F: FnMut(Self) -> bool>(self, enters: F) -> Walk<'t, F> {
        Walk {
            tree: self.tree,
            next: self.id,
            end: self.data().after,
            enters,
        }
    }

    /// 自分が `other` か、その子孫か。
    #[must_use]
    pub fn is_within(self, other: Self) -> bool {
        (other.id..other.data().after).contains(&self.id)
    }

    /// 自分が、`read` などの入力先の変数なら、その名前の範囲。
    #[must_use]
    pub fn input(self) -> Option<&'t Input> {
        self.tree.inputs.get(&self.id)
    }

    /// 変数の代入か、関数の定義か。
    #[must_use]
    pub fn is_definition(self) -> bool {
        self.is(&[Kind::VariableAssignment, Kind::FunctionDefinition])
    }

    /// 変数かコマンドの名前か。
    #[must_use]
    pub fn is_reference(self) -> bool {
        self.is(&[Kind::VariableName, Kind::CommandName])
    }

    /// `$a` か `${a}` か。
    #[must_use]
    pub fn is_expansion(self) -> bool {
        self.is(&[Kind::Expansion, Kind::SimpleExpansion])
    }

    /// 名前の範囲。入力先では引用符を除いた名前だけ、ほかは節の全体。
    #[must_use]
    pub fn name_range(self) -> TextRange {
        self.input().map_or(self.range(), |input| input.range)
    }

    /// 実行しなくても決まる、文字列の値。変数やコマンドの置き換えを含めば `None`。
    #[must_use]
    pub fn static_string(self) -> Option<Cow<'t, str>> {
        match self.kind() {
            Kind::Word => Some(self.text().into()),
            Kind::String | Kind::RawString => {
                let mut children = self.named_children();
                match (children.next(), children.next()) {
                    (None, _) => {
                        let text = self.text();
                        let end = text.len().saturating_sub(1);
                        Some(text.get(1..end).unwrap_or_default().into())
                    }
                    (Some(only), None) if only.kind() == Kind::StringContent => {
                        Some(only.text().into())
                    }
                    _ => None,
                }
            }
            Kind::Concatenation => {
                let mut value = String::new();
                for child in self.named_children() {
                    // 文法では、つないだものの中に、つないだものは入らない。
                    if child.kind() == Kind::Concatenation {
                        return None;
                    }
                    value.push_str(&child.static_string()?);
                }
                Some(value.into())
            }
            _ => None,
        }
    }
}

/// [`Node::walk`] の返すもの。
#[derive(Clone)]
pub struct Walk<'t, F> {
    tree: &'t Tree,
    next: u32,
    end: u32,
    enters: F,
}

impl<'t, F: FnMut(Node<'t>) -> bool> Iterator for Walk<'t, F> {
    type Item = Node<'t>;

    fn next(&mut self) -> Option<Node<'t>> {
        if self.next >= self.end {
            return None;
        }
        let node = Node::new(self.tree, self.next);
        self.next = if (self.enters)(node) {
            self.next + 1
        } else {
            node.data().after
        };
        Some(node)
    }
}
