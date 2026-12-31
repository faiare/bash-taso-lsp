//! 作業フォルダー。片方がもう片方の中にあってもよい。

use std::path::{Path, PathBuf};
use std::sync::Arc;

/// 相手の並べた順の、作業フォルダー。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Folders(Arc<[PathBuf]>);

impl Folders {
    /// 同じものは 1 つにする。
    pub fn new(paths: impl IntoIterator<Item = impl Into<PathBuf>>) -> Self {
        let mut folders: Vec<PathBuf> = Vec::new();
        for path in paths {
            let path = path.into();
            if !folders.contains(&path) {
                folders.push(path);
            }
        }
        Self(folders.into())
    }

    pub fn iter(&self) -> impl Iterator<Item = &Path> {
        self.0.iter().map(PathBuf::as_path)
    }

    /// `path` の属するフォルダーと、そこからのパス。重なっていれば、いちばん内側のもの。
    #[must_use]
    pub fn split<'a>(&'a self, path: &'a Path) -> Option<(&'a Path, &'a Path)> {
        let containing = self
            .iter()
            .filter_map(|folder| Some((folder, path.strip_prefix(folder).ok()?)));
        containing.min_by_key(|(_, inner)| inner.as_os_str().len())
    }

    /// `path` の中の `source` を探す起点になる、作業フォルダー。外のファイルでは、初めのフォルダー。
    #[must_use]
    pub fn root_of<'a>(&'a self, path: &'a Path) -> Option<&'a Path> {
        let containing = self.split(path).map(|(folder, _)| folder);
        containing.or_else(|| self.iter().next())
    }

    /// `removed` を除いて、`added` を加えたもの。
    #[must_use]
    pub fn changed(&self, removed: &[PathBuf], added: &[PathBuf]) -> Self {
        let kept = self.0.iter().filter(|folder| !removed.contains(folder));
        Self::new(kept.chain(added))
    }
}
