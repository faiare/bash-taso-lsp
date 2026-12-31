//! 参照と、同じ名前の強調への答え。

use std::sync::atomic::AtomicBool;

use lsp_server::ResponseError;
use lsp_types::{DocumentHighlight, Range};
use serde_json::Value;

use super::places::locations;
use super::pointed::Pointed;
use super::position::Positions;
use super::query::{Answer, Client, Each};
use crate::origin::word_at;
use crate::references::{occurrences, references};
use crate::text::TextRange;

/// 語がなければ `null`。`include_declaration` でなければ、本家と同じく、尋ねられた所だけを除く。
pub fn list(
    pointed: &Pointed,
    include_declaration: bool,
    cancelled: &AtomicBool,
) -> Result<Answer, ResponseError> {
    let locale = pointed.client.locale;
    let Some(word) = word_at(&pointed.tree, pointed.offset) else {
        return Answer::new(Value::Null, locale);
    };
    // 取り消された要求の答えは、捨てられる。
    let Some(mut found) = references(&pointed.origin(), word, cancelled) else {
        return Answer::new(Value::Null, locale);
    };
    if !include_declaration {
        let own = found.iter_mut().filter(|file| *file.path == *pointed.path);
        own.for_each(|file| file.ranges.retain(|range| !range.touches(pointed.offset)));
    }
    let files = found.iter().filter_map(|file| {
        let uri = pointed.snapshot.uri(&file.path)?;
        Some((uri, ranges(pointed.client, &file.source, &file.ranges)))
    });
    let files: Vec<_> = files.collect();
    Answer::new(Each(locations(&files)), locale)
}

/// 語がなければ `null`。
pub fn highlights(pointed: &Pointed) -> Result<Answer, ResponseError> {
    let locale = pointed.client.locale;
    let Some(word) = word_at(&pointed.tree, pointed.offset) else {
        return Answer::new(Value::Null, locale);
    };
    let found = occurrences(&pointed.tree, word);
    let ranges = ranges(pointed.client, &pointed.tree.source, &found);
    let highlights = ranges
        .into_iter()
        .map(|range| DocumentHighlight { range, kind: None });
    Answer::new(Each(highlights), locale)
}

/// `source` の中の `found` を、相手の数え方にしたもの。
pub fn ranges(client: Client, source: &str, found: &[TextRange]) -> Vec<Range> {
    let ends = found.iter().flat_map(|range| [range.start, range.end]);
    let positions = Positions::new(client.encoding, source.as_bytes(), ends.collect());
    found.iter().map(|range| positions.range(*range)).collect()
}
