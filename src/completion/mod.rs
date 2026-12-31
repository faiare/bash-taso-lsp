// Ported from bash-language-server (MIT, Copyright (c) 2018 Mads Hartmann): server/src/server.ts, server/src/analyser.ts @ e80ae931e3c85188594d8c2600036d62d3dec245
//! 書きかけの位置の候補。

mod snippets;
mod words;

use std::ops::Bound;
use std::sync::atomic::AtomicBool;

pub use snippets::{SNIPPETS, Snippet};
pub use words::{BUILTINS, RESERVED_WORDS};

use crate::declarations::SymbolKind;
use crate::external::Tools;
use crate::external::options::options;
use crate::folders::Folders;
use crate::origin::{Origin, Visible, word_at};
use crate::syntax::{Kind, Tree};
use crate::text::TextRange;

pub struct Request<'a> {
    pub origin: Origin<'a>,
    /// カーソルの位置。
    pub offset: u32,
    pub tools: &'a Tools,
    pub folders: &'a Folders,
    /// スニペットも挙げる。
    pub snippets: bool,
}

pub struct Completion<'a> {
    /// 選んだ候補で置き換える範囲。
    pub range: TextRange,
    pub items: Vec<Item<'a>>,
}

pub enum Item<'a> {
    ReservedWord(&'static str),
    Symbol(Visible<'a>),
    /// `PATH` のコマンド。
    Command(&'a str),
    Builtin(&'static str),
    /// コマンドのオプション。
    Option(String),
    Snippet(&'static Snippet),
}

impl Item<'_> {
    #[must_use]
    pub fn label(&self) -> &str {
        match self {
            Self::ReservedWord(word) | Self::Builtin(word) => word,
            Self::Symbol(visible) => &visible.symbol.name,
            Self::Command(name) => name,
            Self::Option(option) => option,
            Self::Snippet(snippet) => snippet.label,
        }
    }
}

/// 候補。同じ名前のものは、種類が違えば、どれも挙げる。
#[must_use]
pub fn complete<'a>(request: &Request<'a>, cancelled: &AtomicBool) -> Completion<'a> {
    let origin = request.origin;
    let (tree, offset) = (origin.tree, request.offset);
    let here = TextRange::new(offset, offset);
    let with = |range, items| Completion { range, items };
    let nothing = || with(here, Vec::new());

    let before = before(tree, offset);
    let Some(word) = word_at(tree, before) else {
        // 何かの途中では挙げない。
        let rest = tree.source.get(offset as usize..).unwrap_or_default();
        let is_free = rest.is_empty() || rest.starts_with([' ', '\n', '\r']);
        return if is_free {
            with(here, listed(request, "", Vec::new(), Vec::new()))
        } else {
            nothing()
        };
    };
    let range = range_in(tree, word);
    // `{` は、`${` のために候補を開く文字にしてある。
    if word.starts_with('#') || word == "{" || word.contains('\n') || !range.touches(offset) {
        return nothing();
    }
    let mut symbols = origin.visible(offset);
    if ["$", "${"].contains(&word) {
        if range.end != offset {
            return nothing();
        }
        symbols.retain(|visible| visible.symbol.kind == SymbolKind::Variable);
        let symbols = origin.unique(symbols).into_iter();
        return with(here, symbols.map(Item::Symbol).collect());
    }
    symbols.retain(|visible| visible.symbol.name.starts_with(word));
    let command = word.starts_with('-').then(|| command_at(tree, before));
    let options = command.flatten().map(|command| {
        let (tools, folders) = (request.tools, request.folders);
        options(tools, folders, command, word, cancelled)
    });
    let options = options.unwrap_or_default();
    with(
        range,
        listed(request, word, origin.unique(symbols), options),
    )
}

/// `symbols` と `options` に、文書によらない候補のうち `word` で始まるものを合わせたもの。
fn listed<'a>(
    request: &Request<'a>,
    word: &str,
    symbols: Vec<Visible<'a>>,
    options: Vec<String>,
) -> Vec<Item<'a>> {
    let starts = |label: &str| label.starts_with(word);
    let fixed = |words: &'static [&'static str]| words.iter().copied().filter(move |it| starts(it));
    let commands = request.tools.executables.names();
    let commands = commands.range::<str, _>((Bound::Included(word), Bound::Unbounded));
    let commands = commands
        .map(String::as_str)
        .take_while(|name| starts(name))
        .filter(|name| !BUILTINS.contains(name));
    let snippets = SNIPPETS.iter().filter(|_| request.snippets);
    let snippets = snippets.filter(|snippet| starts(snippet.label));
    fixed(RESERVED_WORDS)
        .map(Item::ReservedWord)
        .chain(symbols.into_iter().map(Item::Symbol))
        .chain(commands.map(Item::Command))
        .chain(fixed(BUILTINS).map(Item::Builtin))
        .chain(options.into_iter().map(Item::Option))
        .chain(snippets.map(Item::Snippet))
        .collect()
}

/// 同じ行の、カーソルの前の文字の位置。行頭ではカーソルの位置。
fn before(tree: &Tree, offset: u32) -> u32 {
    let before = tree.source.get(..offset as usize).unwrap_or_default();
    match before.chars().next_back() {
        Some(letter) if letter != '\n' => {
            offset - u32::try_from(letter.len_utf8()).unwrap_or_default()
        }
        _ => offset,
    }
}

/// ソースの一部である `word` の範囲。
fn range_in(tree: &Tree, word: &str) -> TextRange {
    let start = word.as_ptr().addr() - tree.source.as_ptr().addr();
    TextRange::at(start, word.len())
}

/// `offset` を囲むコマンドの名前。
fn command_at(tree: &Tree, offset: u32) -> Option<&str> {
    let node = tree.node_at(offset);
    let command = std::iter::once(node)
        .chain(node.ancestors())
        .find(|node| node.kind() == Kind::Command)?;
    let mut children = command.named_children();
    let name = children.find(|child| child.kind() == Kind::CommandName)?;
    Some(name.text().trim())
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn snippets_have_unique_labels() {
        let labels: HashSet<_> = SNIPPETS.iter().map(|snippet| snippet.label).collect();
        assert_eq!(labels.len(), SNIPPETS.len());
    }
}
