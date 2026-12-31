// Ported from bash-language-server (MIT, Copyright (c) 2018 Mads Hartmann): server/src/analyser.ts, server/src/util/fs.ts @ e80ae931e3c85188594d8c2600036d62d3dec245
//! ファイルの収集と、読み直し。

use std::collections::{HashSet, VecDeque};
use std::fs::{self, File};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use rayon::prelude::*;

use crate::dialect::Dialect;
use crate::folders::Folders;
use crate::glob::Glob;
use crate::index::{Index, Summary};
use crate::log::log;
use crate::settings::{DEFAULT_GLOB, Settings};
use crate::syntax::{MAX_SOURCE, Tree};

/// 収集で見るディレクトリの数の上限。
const MAX_DIRECTORIES: usize = 10_000;

/// 収集にかけてよい時間。
const MAX_TIME: Duration = Duration::from_secs(10);

/// 普通のファイルの中身。大きすぎるもの、UTF-8 でないものは `None`。
#[must_use]
pub fn read(path: &Path) -> Option<String> {
    // 名前付きパイプなどは、開くだけで止まる。
    let is_readable = |size: u64| size <= MAX_SOURCE as u64;
    let metadata = fs::metadata(path).ok()?;
    if !metadata.is_file() || !is_readable(metadata.len()) {
        return None;
    }
    let mut source = String::new();
    // 読む間に大きくなることもある。
    let mut file = File::open(path).ok()?.take(MAX_SOURCE as u64 + 1);
    file.read_to_string(&mut source).ok()?;
    is_readable(source.len() as u64).then_some(source)
}

#[must_use]
pub fn read_tree(path: &Path) -> Option<Tree> {
    read(path).map(Tree::parse)
}

/// 作業フォルダーのファイルと、そこから `source` でたどれるファイルの索引。`cancelled` なら、途中まで。
#[must_use]
pub fn load(folders: &Folders, settings: &Settings, cancelled: &AtomicBool) -> Index {
    let deadline = Instant::now() + MAX_TIME;
    let is_stopped = || cancelled.load(Ordering::Relaxed) || Instant::now() >= deadline;
    let paths = collect(folders, settings, &is_stopped);
    let found = paths.into_par_iter().filter_map(|path| {
        if is_stopped() {
            return None;
        }
        let source = read(&path)?;
        // 扱わないシェルのもの。`source` されるか開かれれば読む。
        Dialect::of(&path.to_string_lossy(), &source).name?;
        Some((
            Arc::from(&*path),
            Arc::new(summarize(&path, source, folders)),
        ))
    });
    let mut index = Index::new(found.collect::<Vec<_>>());
    add_sourced(&mut index, folders, cancelled);
    if Instant::now() >= deadline {
        log!(
            Warning,
            "stopped reading the workspace after {} seconds; narrow `globPattern` or `backgroundAnalysisIgnore`",
            MAX_TIME.as_secs()
        );
    }
    index
}

fn summarize(path: &Path, source: String, folders: &Folders) -> Summary {
    let tree = Tree::parse(source);
    if !tree.is_complete() {
        log!(Warning, "gave up parsing {}", path.display());
    }
    Summary::new(&tree, path).resolved(path, folders, None)
}

/// `source` の行き先を、残らず読む。読めないものは、何もないファイルとする。
fn add_sourced(index: &mut Index, folders: &Folders, cancelled: &AtomicBool) {
    let mut missing = index.missing();
    while !missing.is_empty() && !cancelled.load(Ordering::Relaxed) {
        let found = missing.into_par_iter().map(|path| {
            let summary = read(&path).map(|source| summarize(&path, source, folders));
            (path, Arc::new(summary.unwrap_or_default()))
        });
        // 長くつながっていても、読んだものの行き先だけを見る。
        let mut next = HashSet::new();
        for (path, summary) in found.collect::<Vec<_>>() {
            next.extend(summary.targets().cloned());
            index.set(path, Some(summary));
        }
        next.retain(|path| index.file(path).is_none());
        missing = next;
    }
}

/// 読み直した結果。
pub struct Reloaded {
    pub files: Vec<Change>,
}

impl Reloaded {
    /// `paths` を、何もないファイルとしたもの。
    #[must_use]
    pub fn empty(paths: &HashSet<PathBuf>) -> Self {
        let files = paths.iter().map(|path| Change {
            path: Arc::from(&**path),
            after: Some(Arc::default()),
        });
        Self {
            files: files.collect(),
        }
    }
}

pub struct Change {
    pub path: Arc<Path>,
    /// ファイルがなくなれば `None`。
    pub after: Option<Arc<Summary>>,
}

/// 変わったかもしれない `changed` を読み直し、増えたり消えたりしたファイルを指す `source` を確かめ直す。
///
/// 索引にないものは、`source` されるか、設定の glob に当たれば加える。
#[must_use]
pub fn reload(
    index: &Index,
    folders: &Folders,
    settings: &Settings,
    changed: &HashSet<PathBuf>,
    cancelled: &AtomicBool,
) -> Reloaded {
    let mut after = index.clone();
    let collector = Collector::new(settings);
    // 消えたディレクトリの中のファイルは、1 つずつ知らされないことがある。
    let known = index.files().map(|(path, _)| path);
    let inside = known.filter(|path| {
        let mut above = path.ancestors().skip(1);
        above.any(|directory| changed.contains(directory))
    });
    let paths: HashSet<Arc<Path>> = changed.iter().map(|path| Arc::from(&**path)).collect();
    let paths: HashSet<Arc<Path>> = paths.into_iter().chain(inside.cloned()).collect();
    let mut count = index.files().count();
    for path in &paths {
        let is_known = index.file(path).is_some();
        if !is_known
            && (count >= settings.background_analysis_max_files
                || !collector.collects(folders, path))
        {
            continue;
        }
        let Some(source) = read(path) else {
            after.set(path.clone(), None);
            continue;
        };
        if is_known || Dialect::of(&path.to_string_lossy(), &source).name.is_some() {
            count += usize::from(!is_known);
            after.set(
                path.clone(),
                Some(Arc::new(summarize(path, source, folders))),
            );
        }
    }
    let others = index
        .files()
        .filter(|(path, summary)| !summary.sources.is_empty() && !paths.contains(*path));
    for (path, summary) in others {
        let resolved = Summary::clone(summary).resolved(path, folders, None);
        if resolved != **summary {
            after.set(path.clone(), Some(Arc::new(resolved)));
        }
    }
    add_sourced(&mut after, folders, cancelled);

    let removed = index.files().filter(|(path, _)| after.file(path).is_none());
    let removed = removed.map(|(path, _)| Change {
        path: path.clone(),
        after: None,
    });
    let set = after.files().filter_map(|(path, after)| {
        let before = index.file(path);
        let is_same = before.is_some_and(|before| Arc::ptr_eq(before, after));
        (!is_same).then(|| Change {
            path: path.clone(),
            after: Some(after.clone()),
        })
    });
    Reloaded {
        files: removed.chain(set).collect(),
    }
}

/// 設定の、裏で読むファイル。
pub struct Collector {
    wanted: Glob,
    ignored: Vec<Glob>,
    /// 名前が `.` で始まるディレクトリを見ない。既定の glob は、どうせ当たらない。
    skips_hidden: bool,
}

impl Collector {
    #[must_use]
    pub fn new(settings: &Settings) -> Self {
        let mut ignored = Vec::new();
        for pattern in &settings.background_analysis_ignore {
            ignored.push(Glob::new(pattern, true));
            // 中のすべてを除くなら、ディレクトリそのものを見ない。
            if let Some(directory) = pattern.strip_suffix("/**") {
                ignored.push(Glob::new(directory, true));
            }
        }
        Self {
            wanted: Glob::new(&settings.glob_pattern, false),
            ignored,
            skips_hidden: settings.glob_pattern == DEFAULT_GLOB,
        }
    }

    /// `path` が、どれかの作業フォルダーの、裏で読むファイルか。
    #[must_use]
    pub fn collects(&self, folders: &Folders, path: &Path) -> bool {
        let mut folders = folders.iter();
        folders.any(|folder| {
            let Some(inner) = path.strip_prefix(folder).ok() else {
                return false;
            };
            let mut above = inner.ancestors().skip(1);
            self.is_wanted(inner) && !above.any(|directory| self.is_ignored(directory))
        })
    }

    fn is_wanted(&self, inner: &Path) -> bool {
        self.wanted.matches(&written(inner)) && !self.is_ignored(inner)
    }

    fn is_ignored(&self, inner: &Path) -> bool {
        let inner = written(inner);
        !inner.is_empty() && self.ignored.iter().any(|glob| glob.matches(&inner))
    }
}

/// glob と比べる形。
fn written(path: &Path) -> String {
    let path = path.to_string_lossy();
    if cfg!(windows) {
        path.replace('\\', "/")
    } else {
        path.into_owned()
    }
}

/// 裏で読むファイル。浅いものから、名前の順。
fn collect(folders: &Folders, settings: &Settings, is_stopped: &dyn Fn() -> bool) -> Vec<PathBuf> {
    let limit = settings.background_analysis_max_files;
    let collector = Collector::new(settings);
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    let mut left: VecDeque<(&Path, PathBuf)> = VecDeque::new();
    if limit > 0 {
        left.extend(folders.iter().map(|folder| (folder, folder.to_owned())));
    }
    let mut read = 0;
    while let Some((folder, directory)) = left.pop_front() {
        if is_stopped() {
            break;
        }
        if read == MAX_DIRECTORIES {
            log!(
                Warning,
                "stopped searching the workspace after {MAX_DIRECTORIES} directories; narrow `backgroundAnalysisIgnore`"
            );
            break;
        }
        read += 1;
        let Ok(entries) = fs::read_dir(&directory) else {
            continue;
        };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(fs::DirEntry::file_name);
        for entry in entries {
            let path = entry.path();
            let name = entry.file_name();
            if collector.skips_hidden && name.to_string_lossy().starts_with('.') {
                continue;
            }
            let Ok(inner) = path.strip_prefix(folder) else {
                continue;
            };
            let Ok(mut kind) = entry.file_type() else {
                continue;
            };
            let is_link = kind.is_symlink();
            if is_link {
                let Ok(metadata) = fs::metadata(&path) else {
                    continue;
                };
                kind = metadata.file_type();
            }
            if kind.is_dir() {
                let is_cycle = is_link && links_to_ancestor(&path);
                if !is_cycle && !collector.is_ignored(inner) {
                    left.push_back((folder, path));
                }
            } else if kind.is_file() && collector.is_wanted(inner) && seen.insert(path.clone()) {
                found.push(path);
                if found.len() == limit {
                    return found;
                }
            }
        }
    }
    found
}

/// 自分を含むディレクトリへのリンクか。輪には、必ずリンクから入る。
fn links_to_ancestor(link: &Path) -> bool {
    let Ok(target) = link.canonicalize() else {
        return true;
    };
    let mut above = link.ancestors().skip(1);
    above.any(|directory| directory.canonicalize().is_ok_and(|real| real == target))
}
