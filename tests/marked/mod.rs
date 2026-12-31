//! ディスクを使わないプロジェクトと、印の付いたソース。
//!
//! ソースの中の `$0` はカーソル（Bash の `$0` は書けない）、`«…»` は範囲を表す。

#![allow(dead_code, reason = "試験ごとに一部だけを使う")]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use bash_taso_lsp::index::{Index, Summary};
use bash_taso_lsp::origin::Origin;
use bash_taso_lsp::sources::Sources;
use bash_taso_lsp::sourcing::{Wanted, normalized};
use bash_taso_lsp::syntax::Tree;
use bash_taso_lsp::text::TextRange;

/// 印を除いたソースと、カーソル、範囲。
pub fn marked(source: &str) -> (String, Option<u32>, Vec<TextRange>) {
    let (mut text, mut cursor, mut ranges) = (String::new(), None, Vec::new());
    let mut start = 0;
    let mut rest = source;
    while let Some(letter) = rest.chars().next() {
        let at = u32::try_from(text.len()).unwrap();
        if let Some(after) = rest.strip_prefix("$0") {
            cursor = Some(at);
            rest = after;
            continue;
        }
        match letter {
            '«' => start = at,
            '»' => ranges.push(TextRange::new(start, at)),
            _ => text.push(letter),
        }
        rest = &rest[letter.len_utf8()..];
    }
    (text, cursor, ranges)
}

pub struct Project {
    trees: BTreeMap<PathBuf, Arc<Tree>>,
    index: Index,
    path: PathBuf,
    pub offset: u32,
    /// `«…»` のある所。`ファイル:始まり-終わり`。
    pub places: Vec<String>,
    pub everything: bool,
}

impl Sources for Project {
    fn tree(&self, path: &Path) -> Option<Arc<Tree>> {
        self.trees.get(path).cloned()
    }

    fn text(&self, path: &Path) -> Option<Arc<str>> {
        self.trees.get(path).map(|tree| tree.source.clone())
    }
}

pub fn show(path: &Path, range: TextRange) -> String {
    let name = path.file_name().unwrap().to_str().unwrap();
    format!("{name}:{}-{}", range.start, range.end)
}

impl Project {
    /// `source` の行き先は、`files` の中だけで探す。
    pub fn new(files: &[(&str, &str)]) -> Self {
        let (mut trees, mut places) = (BTreeMap::new(), Vec::new());
        let mut asked = None;
        for (name, source) in files {
            let (text, cursor, ranges) = marked(source);
            let path = Path::new("/p").join(name);
            places.extend(ranges.into_iter().map(|range| show(&path, range)));
            if let Some(cursor) = cursor {
                asked = Some((path.clone(), cursor));
            }
            trees.insert(path, Arc::new(Tree::parse(text)));
        }
        let summaries = trees.iter().map(|(path, tree)| {
            let mut summary = Summary::new(tree, path);
            for source in &mut summary.sources {
                let Wanted::Path(wanted) = &source.wanted else {
                    continue;
                };
                let target = normalized(&Path::new("/p").join(&**wanted));
                source.target = trees.contains_key(&target).then(|| target.into());
            }
            (Arc::from(&**path), Arc::new(summary))
        });
        let index = Index::new(summaries.collect::<Vec<_>>());
        let (path, offset) = asked.expect("$0 がない");
        places.sort();
        Self {
            trees,
            index,
            path,
            offset,
            places,
            everything: false,
        }
    }

    pub fn origin(&self) -> Origin<'_> {
        Origin {
            index: &self.index,
            sources: self,
            path: &self.path,
            tree: &self.trees[&self.path],
            everything: self.everything,
        }
    }
}
