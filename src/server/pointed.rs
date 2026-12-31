//! 尋ねられた文書と位置。

use std::path::Path;
use std::sync::Arc;

use lsp_types::{Position, Range};

use super::query::{Client, Snapshot};
use crate::origin::Origin;
use crate::sources::Sources as _;
use crate::syntax::Tree;
use crate::text::TextRange;

pub struct Pointed<'a> {
    pub snapshot: &'a Snapshot,
    pub client: Client,
    pub path: &'a Path,
    pub tree: Arc<Tree>,
    /// カーソルの位置。
    pub offset: u32,
}

impl<'a> Pointed<'a> {
    /// 読めないファイルなら `None`。
    pub fn new(
        snapshot: &'a Snapshot,
        path: &'a Path,
        position: Position,
        client: Client,
    ) -> Option<Self> {
        let tree = snapshot.tree(path)?;
        Some(Self {
            snapshot,
            client,
            path,
            offset: client.encoding.at(&tree.source, position),
            tree,
        })
    }

    pub fn origin(&self) -> Origin<'_> {
        Origin {
            index: &self.snapshot.index,
            sources: self.snapshot,
            path: self.path,
            tree: &self.tree,
            everything: self.snapshot.settings.include_all_workspace_symbols,
        }
    }

    /// 尋ねられた文書の中の範囲。
    pub fn range(&self, range: TextRange) -> Range {
        let source = self.tree.source.as_bytes();
        self.client.encoding.range(source, range)
    }
}
