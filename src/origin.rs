// Ported from bash-language-server (MIT, Copyright (c) 2018 Mads Hartmann): server/src/analyser.ts @ e80ae931e3c85188594d8c2600036d62d3dec245
//! 尋ねられた位置と、そこから見える宣言。定義・ホバー・補完・改名などの、共通の入り口。

use std::borrow::Cow;
use std::path::Path;
use std::sync::Arc;

use crate::declarations::{self, Symbol, SymbolKind};
use crate::index::{Declared, Index};
use crate::sources::Sources;
use crate::syntax::{Kind, Node, Tree};
use crate::text::TextRange;

/// 尋ねられたファイルと、その周り。
#[derive(Clone, Copy)]
pub struct Origin<'a> {
    pub index: &'a Index,
    pub sources: &'a dyn Sources,
    pub path: &'a Path,
    pub tree: &'a Tree,
    /// 設定 `includeAllWorkspaceSymbols`。
    pub everything: bool,
}

/// ファイルの中の範囲。
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Place {
    pub path: Arc<Path>,
    pub range: TextRange,
}

/// 見えている宣言。
#[derive(Clone, Debug)]
pub struct Visible<'a> {
    pub path: Arc<Path>,
    pub symbol: Cow<'a, Symbol>,
    /// ほかのファイルの宣言の、すぐ上のコメント。このファイルのものは [`crate::describe::comment_above`] で読む。
    pub comment: Option<&'a str>,
}

/// 名前を変えられるもの。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pointed<'t> {
    pub word: &'t str,
    pub range: TextRange,
    pub kind: SymbolKind,
}

impl<'a> Origin<'a> {
    /// `offset` から見える宣言。このファイルのものが先。ファイルが違えば、同じ名前もありうる。
    #[must_use]
    pub fn visible(&self, offset: u32) -> Vec<Visible<'a>> {
        let own: Arc<Path> = self.path.into();
        let symbols = declarations::visible(self.tree, offset).into_iter();
        let mut found: Vec<Visible> = symbols
            .map(|symbol| Visible {
                path: own.clone(),
                symbol: Cow::Owned(symbol),
                comment: None,
            })
            .collect();
        let paths = self.index.reachable(self.path, self.everything);
        for path in paths.into_iter().filter(|path| **path != *own) {
            let summary = self.index.file(&path).map(|summary| &summary.symbols);
            let symbols = summary.into_iter().flat_map(|symbols| symbols.iter());
            found.extend(symbols.map(|Declared { symbol, comment }| Visible {
                path: path.clone(),
                symbol: Cow::Borrowed(symbol),
                comment: comment.as_deref(),
            }));
        }
        found
    }

    /// [`Self::visible`] のうち、名前が `word` のもの。
    #[must_use]
    pub fn declared(&self, word: &str, offset: u32) -> Vec<Visible<'a>> {
        let mut found = self.visible(offset);
        found.retain(|visible| &*visible.symbol.name == word);
        found
    }

    /// 同じ名前と種類のものを 1 つにする。このファイルのものを優先する。
    #[must_use]
    pub fn unique(&self, mut found: Vec<Visible<'a>>) -> Vec<Visible<'a>> {
        found.sort_by_key(|visible| *visible.path != *self.path);
        let mut seen = std::collections::HashSet::new();
        found.retain(|visible| seen.insert((visible.symbol.name.clone(), visible.symbol.kind)));
        found
    }
}

/// `offset` の語。変数・コマンド・引数・コメントなどの、子のない節の文字列。
#[must_use]
pub fn word_at(tree: &Tree, offset: u32) -> Option<&str> {
    let node = tree.node_at(offset);
    if let Some(range) = input_at(node, offset) {
        return Some(range.of(&tree.source));
    }
    let text = node.text().trim();
    (!node.has_children() && !text.is_empty()).then_some(text)
}

/// `offset` の、変数か関数の名前。
#[must_use]
pub fn symbol_at(tree: &Tree, offset: u32) -> Option<Pointed<'_>> {
    let node = tree.node_at(offset);
    let kind = if node.kind() == Kind::VariableName {
        Some(SymbolKind::Variable)
    } else {
        let parent = node.parent().filter(|_| node.kind() == Kind::Word);
        let is_name =
            parent.is_some_and(|parent| parent.is(&[Kind::FunctionDefinition, Kind::CommandName]));
        is_name.then_some(SymbolKind::Function)
    };
    let (range, kind) = match kind {
        Some(kind) => (node.range(), kind),
        None => (input_at(node, offset)?, SymbolKind::Variable),
    };
    Some(Pointed {
        word: range.of(&tree.source),
        range,
        kind,
    })
}

/// `node` かその親が、`read` などの入力先で、`offset` がその名前に触れていれば、名前の範囲。
fn input_at(node: Node, offset: u32) -> Option<TextRange> {
    let input = node.input().or_else(|| node.parent()?.input())?;
    input.range.touches(offset).then_some(input.range)
}
