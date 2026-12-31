// Ported from bash-language-server (MIT, Copyright (c) 2018 Mads Hartmann): server/src/analyser.ts @ e80ae931e3c85188594d8c2600036d62d3dec245
//! 開いた文書と、裏で読んだファイルの宣言と、`source` によるつながり。
//!
//! 構文木は持たない。要るときは [`crate::sources::Sources`] から読む。

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use crate::declarations::{self, Symbol};
use crate::describe::comment_above;
use crate::folders::Folders;
use crate::sourcing::{self, Finder, SourceCommand};
use crate::syntax::Tree;

/// 1 つのファイルの、ほかのファイルから要るもの。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    /// `source` すると使えるようになる宣言。
    pub symbols: Arc<[Declared]>,
    pub sources: Vec<SourceCommand>,
}

/// 宣言と、そのすぐ上のコメント。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Declared {
    pub symbol: Symbol,
    pub comment: Option<Box<str>>,
}

impl Summary {
    /// `source` の行き先は、まだ探していない。
    #[must_use]
    pub fn new(tree: &Tree, path: &Path) -> Self {
        let symbols = declarations::global(tree).into_iter();
        let symbols = symbols.map(|symbol| Declared {
            comment: comment_above(tree, symbol.line).map(Into::into),
            symbol,
        });
        Self {
            symbols: symbols.collect(),
            sources: sourcing::commands(tree, sourcing::is_bats(path)),
        }
    }

    /// 行き先を探したもの。`before` に同じ行き先があれば、ディスクを見ずに使う。
    #[must_use]
    pub fn resolved(mut self, path: &Path, folders: &Folders, before: Option<&Self>) -> Self {
        let finder = Finder::new(path, folders.root_of(path));
        for source in &mut self.sources {
            let mut known = before.iter().flat_map(|before| &before.sources);
            let known = known.find(|known| known.wanted == source.wanted);
            source.target = match known {
                Some(known) => known.target.clone(),
                None => finder.find(&source.wanted),
            };
        }
        self
    }

    fn targets(&self) -> impl Iterator<Item = &Arc<Path>> {
        self.sources
            .iter()
            .filter_map(|source| source.target.as_ref())
    }
}

/// 知っているファイルのすべて。パスの順。
#[derive(Clone, Default)]
pub struct Index {
    files: BTreeMap<Arc<Path>, Arc<Summary>>,
}

impl Index {
    #[must_use]
    pub fn new(files: impl IntoIterator<Item = (Arc<Path>, Arc<Summary>)>) -> Self {
        Self {
            files: files.into_iter().collect(),
        }
    }

    #[must_use]
    pub fn file(&self, path: &Path) -> Option<&Arc<Summary>> {
        self.files.get(path)
    }

    pub fn files(&self) -> impl Iterator<Item = (&Arc<Path>, &Arc<Summary>)> {
        self.files.iter()
    }

    /// `summary` がなければ除く。内容が変わったかを返す。
    pub fn set(&mut self, path: Arc<Path>, summary: Option<Arc<Summary>>) -> bool {
        match summary {
            Some(summary) => {
                let before = self.files.insert(path, summary.clone());
                before.is_none_or(|before| before != summary)
            }
            None => self.files.remove(&path).is_some(),
        }
    }

    /// `source` の行き先のうち、まだ読んでいないもの。
    #[must_use]
    pub fn missing(&self) -> HashSet<Arc<Path>> {
        let targets = self.files.values().flat_map(|summary| summary.targets());
        let missing = targets.filter(|target| !self.files.contains_key(*target));
        missing.cloned().collect()
    }

    /// `path` から `source` でたどれるファイル。初めに見つけた順。輪があれば `path` も含む。
    #[must_use]
    pub fn sourced(&self, path: &Path) -> Vec<Arc<Path>> {
        let mut seen: HashSet<&Arc<Path>> = HashSet::new();
        let mut found = Vec::new();
        // 深くつながっていてもスタックを使わないよう、再帰しない。
        let targets = |path: &Path| {
            let summary = self.files.get(path);
            summary.into_iter().flat_map(|summary| summary.targets())
        };
        let mut left = vec![targets(path)];
        while let Some(targets_left) = left.last_mut() {
            let Some(target) = targets_left.next() else {
                left.pop();
                continue;
            };
            if seen.insert(target) {
                found.push(target.clone());
                left.push(targets(target));
            }
        }
        found
    }

    /// `path` から見えるファイル。`path` が初め。`everything` なら、知っているものすべて。
    #[must_use]
    pub fn reachable(&self, path: &Path, everything: bool) -> Vec<Arc<Path>> {
        let mut found = vec![Arc::from(path)];
        found.extend(self.sourced(path));
        if everything {
            found.extend(self.files.keys().cloned());
        }
        let mut seen = HashSet::new();
        found.retain(|path| seen.insert(path.clone()));
        found
    }

    /// [`Self::reachable`] を、元の宣言を探す順に並べたもの。`source` される側が先で、`path` はその後。
    #[must_use]
    pub fn reachable_in_order(&self, path: &Path, everything: bool) -> Vec<Arc<Path>> {
        let sourced = self.sourced(path);
        // 尋ねるたびに行き先をたどるので、パスを比べないよう、番号に直しておく。
        let ids: HashMap<&Arc<Path>, usize> = sourced.iter().zip(0..).collect();
        let targets = |path: &Arc<Path>| -> Vec<usize> {
            let summary = self.files.get(path).into_iter();
            let targets = summary.flat_map(|summary| summary.targets());
            targets
                .filter_map(|target| ids.get(target).copied())
                .collect()
        };
        let targets: Vec<Vec<usize>> = sourced.iter().map(targets).collect();

        // 見つけた順に見て、その行き先を後ろに回す。輪があると終わらないので、1 度ずつ。
        // 並びは場所の番号で表し、回すたびに、いちばん大きい番号を付け直す。
        let mut places: Vec<usize> = (0..sourced.len()).collect();
        let mut order: BTreeMap<usize, usize> = (0..sourced.len()).map(|id| (id, id)).collect();
        let mut left: BTreeSet<usize> = (0..sourced.len()).collect();
        let mut last = sourced.len();
        while let Some(place) = left.pop_first() {
            let next = order[&place];
            for target in followed(&targets, next) {
                let place = places[target];
                if target == next {
                    continue;
                }
                order.remove(&place);
                order.insert(last, target);
                if left.remove(&place) {
                    left.insert(last);
                }
                places[target] = last;
                last += 1;
            }
        }
        let mut found: Vec<Arc<Path>> = order.values().map(|id| sourced[*id].clone()).collect();
        found.reverse();
        found.retain(|found| **found != *path);
        found.push(path.into());
        if everything {
            let known: HashSet<Arc<Path>> = found.iter().cloned().collect();
            let others = self.files.keys().filter(|path| !known.contains(*path));
            found.extend(others.cloned());
        }
        found
    }

    /// `path` を、直接か間接に `source` するファイル。`everything` なら、ほかのすべて。
    #[must_use]
    pub fn linked(&self, path: &Path, everything: bool) -> Vec<Arc<Path>> {
        if everything {
            let others = self.files.keys().filter(|other| ***other != *path);
            return others.cloned().collect();
        }
        let mut found: Vec<Arc<Path>> = Vec::new();
        let mut seen: HashSet<Arc<Path>> = HashSet::from([path.into()]);
        let mut left: Vec<Arc<Path>> = vec![path.into()];
        while let Some(target) = left.pop() {
            for (file, summary) in &self.files {
                let is_linked = summary.targets().any(|other| *other == target);
                if is_linked && seen.insert(file.clone()) {
                    found.push(file.clone());
                    left.push(file.clone());
                }
            }
        }
        found
    }
}

/// `start` から `targets` でたどれる番号。[`Index::sourced`] と同じ順。
fn followed(targets: &[Vec<usize>], start: usize) -> Vec<usize> {
    let mut seen = vec![false; targets.len()];
    let mut found = Vec::new();
    let mut left = vec![targets[start].iter()];
    while let Some(targets_left) = left.last_mut() {
        let Some(target) = targets_left.next() else {
            left.pop();
            continue;
        };
        if !std::mem::replace(&mut seen[*target], true) {
            found.push(*target);
            left.push(targets[*target].iter());
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sourcing::Wanted;
    use crate::text::TextRange;

    fn path(at: usize) -> Arc<Path> {
        Path::new(&format!("/p/s{at}.sh")).into()
    }

    /// それぞれのファイルの、`source` の行き先。
    fn index(targets: &[Vec<usize>]) -> Index {
        Index::new(targets.iter().enumerate().map(|(at, targets)| {
            let sources = targets.iter().map(|target| SourceCommand {
                range: TextRange::default(),
                wanted: Wanted::Dynamic,
                target: Some(path(*target)),
            });
            let summary = Summary {
                symbols: Arc::default(),
                sources: sources.collect(),
            };
            (path(at), Arc::new(summary))
        }))
    }

    /// 決まりを、そのまま書いたもの。遅い。
    fn in_order(index: &Index, start: &Path) -> Vec<Arc<Path>> {
        let mut found = index.sourced(start);
        let mut done: HashSet<Arc<Path>> = HashSet::new();
        while let Some(next) = found.iter().find(|path| !done.contains(*path)).cloned() {
            done.insert(next.clone());
            for target in index.sourced(&next) {
                if target != next
                    && let Some(place) = found.iter().position(|path| *path == target)
                {
                    let target = found.remove(place);
                    found.push(target);
                }
            }
        }
        found.reverse();
        found.retain(|found| **found != *start);
        found.push(start.into());
        found
    }

    #[test]
    fn files_are_ordered_as_the_rule_says() {
        assert_eq!(
            index(&[vec![1, 2], vec![2], vec![]]).reachable_in_order(&path(0), false),
            [path(2), path(1), path(0)]
        );
        // 決まった種の、でたらめなつながり。輪と、自分を指すものを含む。
        let mut state = 1_u32;
        let mut random = |below: usize| {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (state >> 16) as usize % below
        };
        for turn in 0..500 {
            let count = 1 + turn % 9;
            let targets: Vec<Vec<usize>> = (0..count)
                .map(|_| (0..random(4)).map(|_| random(count)).collect())
                .collect();
            let index = index(&targets);
            let found = index.reachable_in_order(&path(0), false);
            assert_eq!(found, in_order(&index, &path(0)), "{targets:?}");
        }
    }
}
