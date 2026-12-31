// Ported from bash-language-server (MIT, Copyright (c) 2018 Mads Hartmann): server/src/analyser.ts @ e80ae931e3c85188594d8c2600036d62d3dec245
//! 参照と、同じ名前の強調。同じ綴りをすべて拾い、スコープを見ない。

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use rayon::prelude::*;

use crate::origin::Origin;
use crate::syntax::Tree;
use crate::text::TextRange;

/// 1 つのファイルの中で見つかったもの。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub path: Arc<Path>,
    /// `ranges` を数えた中身。後で読み直すと、変わっていることがある。
    pub source: Arc<str>,
    /// 書かれた順。空ではない。
    pub ranges: Vec<TextRange>,
}

/// 知っているすべてのファイルの、変数・関数・コマンドの名前 `word`。パスの順。取り消されたら `None`。
#[must_use]
pub fn references(origin: &Origin, word: &str, cancelled: &AtomicBool) -> Option<Vec<Found>> {
    let mut paths: Vec<Arc<Path>> = origin.index.files().map(|(path, _)| path.clone()).collect();
    // まだ索引にない文書でも、その中のものは答える。
    if let Err(place) = paths.binary_search_by(|path| (**path).cmp(origin.path)) {
        paths.insert(place, origin.path.into());
    }
    search(origin, paths, word, cancelled, |tree| {
        occurrences(tree, word)
    })
}

/// `paths` のうち `word` を含むものを、`find` で調べる。取り消されたら `None`。
pub(crate) fn search(
    origin: &Origin,
    paths: Vec<Arc<Path>>,
    word: &str,
    cancelled: &AtomicBool,
    find: impl Fn(&Tree) -> Vec<TextRange> + Sync,
) -> Option<Vec<Found>> {
    let is_cancelled = || cancelled.load(Ordering::Relaxed);
    let found = paths.into_par_iter().filter_map(|path| {
        if is_cancelled() {
            return None;
        }
        let read;
        let tree = if *path == *origin.path {
            origin.tree
        } else {
            read = tree_with(origin, &path, word)?;
            &read
        };
        let ranges = find(tree);
        let source = tree.source.clone();
        (!ranges.is_empty()).then_some(Found {
            path,
            source,
            ranges,
        })
    });
    let found = found.collect();
    (!is_cancelled()).then_some(found)
}

/// `path` の構文木。`word` を含まなければ、解析せずに `None`。
pub(crate) fn tree_with(origin: &Origin, path: &Path, word: &str) -> Option<Arc<Tree>> {
    let has_word = origin.sources.text(path)?.contains(word);
    has_word.then(|| origin.sources.tree(path)).flatten()
}

/// ファイルの中の、変数・関数・コマンドの名前 `word`。
#[must_use]
pub fn occurrences(tree: &Tree, word: &str) -> Vec<TextRange> {
    let names = tree.root().descendants().filter_map(|node| {
        if node.input().is_some() {
            Some(node)
        } else if node.is_reference() {
            Some(node.first_named_child().unwrap_or(node))
        } else if node.is_definition() {
            node.first_named_child()
        } else {
            None
        }
    });
    let ranges = names.map(|name| name.name_range());
    let mut found: Vec<_> = ranges
        .filter(|range| range.of(&tree.source) == word)
        .collect();
    // 代入とその変数のように、同じ所を 2 度見る。
    found.sort_unstable();
    found.dedup();
    found
}
