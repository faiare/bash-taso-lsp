//! ファイルの中身を読む口。

use std::path::Path;
use std::sync::Arc;

use crate::syntax::Tree;

/// 開いている文書を、ディスクより優先して読むもの。
pub trait Sources: Sync {
    /// 構文木。読めなければ `None`。
    fn tree(&self, path: &Path) -> Option<Arc<Tree>>;

    /// 中身だけ。読めなければ `None`。
    fn text(&self, path: &Path) -> Option<Arc<str>>;
}
