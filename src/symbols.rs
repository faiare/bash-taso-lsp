// Ported from bash-language-server (MIT, Copyright (c) 2018 Mads Hartmann): server/src/analyser.ts @ e80ae931e3c85188594d8c2600036d62d3dec245
//! ファイルのアウトラインと、名前による宣言の検索。

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::declarations::{self, Symbol, SymbolKind};
use crate::index::Index;
use crate::syntax::Tree;

/// 入れ子にする深さの上限。超えた分は、その深さに並べる。
///
/// 深い JSON は、読めない相手がある（`serde_json` では 128 まで）。1 段で 2 つ深くなる。
const MAX_DEPTH: usize = 32;

/// アウトラインの 1 項目。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub symbol: Symbol,
    /// 関数の中の宣言。
    pub children: Vec<Item>,
}

/// ファイルの中の宣言。書かれた順。
#[must_use]
pub fn declared(tree: &Tree) -> Vec<Symbol> {
    let mut symbols = declarations::all(tree);
    // 書きかけの定義では、名前が空のことがある。
    symbols.retain(|symbol| !symbol.name.trim().is_empty());
    symbols
}

/// [`declared`] の、関数の中のものを入れ子にしたもの。
#[must_use]
pub fn outline(symbols: Vec<Symbol>) -> Vec<Item> {
    let mut top = Vec::new();
    // 開いている関数。外側から順。
    let mut open: Vec<Item> = Vec::new();
    for symbol in symbols {
        while open
            .last()
            .is_some_and(|function| !function.symbol.range.contains_range(symbol.range))
        {
            close(&mut open, &mut top);
        }
        let is_open = symbol.kind == SymbolKind::Function && open.len() + 1 < MAX_DEPTH;
        let item = Item {
            symbol,
            children: Vec::new(),
        };
        if is_open {
            open.push(item);
        } else {
            siblings(&mut open, &mut top).push(item);
        }
    }
    while !open.is_empty() {
        close(&mut open, &mut top);
    }
    top
}

fn close(open: &mut Vec<Item>, top: &mut Vec<Item>) {
    if let Some(item) = open.pop() {
        siblings(open, top).push(item);
    }
}

/// いま開いている関数の子。なければ、いちばん外側。
fn siblings<'a>(open: &'a mut [Item], top: &'a mut Vec<Item>) -> &'a mut Vec<Item> {
    match open.last_mut() {
        Some(function) => &mut function.children,
        None => top,
    }
}

/// 1 つのファイルの、検索に合った宣言。
#[derive(Clone, Debug)]
pub struct Matched<'a> {
    pub path: &'a Arc<Path>,
    /// 空ではない。
    pub symbols: Vec<&'a Symbol>,
}

/// 知っているファイルの、`source` すると使えるようになる宣言のうち、名前に `query` の文字がその順に
/// 現れるもの。大文字と小文字を分ける。ファイルはパスの順。取り消されたら `None`。
#[must_use]
pub fn search<'a>(
    index: &'a Index,
    query: &str,
    cancelled: &AtomicBool,
) -> Option<Vec<Matched<'a>>> {
    let mut found = Vec::new();
    for (path, summary) in index.files() {
        if cancelled.load(Ordering::Relaxed) {
            return None;
        }
        let symbols = summary.symbols.iter().map(|declared| &declared.symbol);
        let symbols = symbols.filter(|symbol| matches(&symbol.name, query));
        let symbols: Vec<_> = symbols.collect();
        if !symbols.is_empty() {
            found.push(Matched { path, symbols });
        }
    }
    Some(found)
}

fn matches(name: &str, query: &str) -> bool {
    let mut letters = name.chars();
    !name.trim().is_empty()
        && query
            .chars()
            .all(|wanted| letters.any(|letter| letter == wanted))
}
