//! ファイルの中の場所を、相手の受け取れる形にする。

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use lsp_types::{Location, Range, Uri};

use super::position::Positions;
use super::query::{Client, Snapshot};
use crate::origin::Place;
use crate::sources::Sources as _;
use crate::text::TextRange;

/// 同じファイルは、1 度だけ読む。
pub struct Places<'a> {
    snapshot: &'a Snapshot,
    client: Client,
    /// 読めなかったファイルは `None`。
    sources: HashMap<Arc<Path>, Option<Arc<str>>>,
}

impl<'a> Places<'a> {
    pub fn new(snapshot: &'a Snapshot, client: Client) -> Self {
        Self {
            snapshot,
            client,
            sources: HashMap::new(),
        }
    }

    /// 1 つのファイルの範囲。多くても、ファイルを 1 度だけ数える。読めなければ `None`。
    pub fn ranges(&mut self, path: &Arc<Path>, ranges: &[TextRange]) -> Option<Vec<Range>> {
        let snapshot = self.snapshot;
        let source = self.sources.entry(path.clone());
        let source = source.or_insert_with(|| snapshot.text(path)).as_ref()?;
        let ends = ranges.iter().flat_map(|range| [range.start, range.end]);
        let positions = Positions::new(self.client.encoding, source.as_bytes(), ends.collect());
        Some(ranges.iter().map(|range| positions.range(*range)).collect())
    }

    /// `places` の、ファイルごとの範囲。同じファイルのものは、続けて並べておく。読めないファイルのものは除く。
    pub fn files(&mut self, places: &[Place]) -> Vec<(Uri, Vec<Range>)> {
        let files = places.chunk_by(|one, other| one.path == other.path);
        let files = files.filter_map(|file| {
            let path = &file[0].path;
            let ranges: Vec<_> = file.iter().map(|place| place.range).collect();
            Some((self.snapshot.uri(path)?, self.ranges(path, &ranges)?))
        });
        files.collect()
    }
}

/// [`Places::files`] の、1 つずつの場所。
pub fn locations(files: &[(Uri, Vec<Range>)]) -> impl Iterator<Item = Location> + Clone {
    files.iter().flat_map(|(uri, ranges)| {
        let ranges = ranges.iter();
        ranges.map(|range| Location::new(uri.clone(), *range))
    })
}
