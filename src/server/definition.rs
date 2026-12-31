//! 定義への答え。

use lsp_server::ResponseError;
use lsp_types::{Location, LocationLink};
use serde_json::Value;

use super::places::Places;
use super::pointed::Pointed;
use super::query::{Answer, Each};
use crate::definition::definitions;

/// 相手の受け取れるもの。
#[derive(Clone, Copy)]
pub struct Support {
    /// `LocationLink` を受け取る。
    pub links: bool,
}

impl Support {
    /// `document` は、相手の `textDocument` の宣言。
    pub fn new(document: &Value) -> Self {
        Self {
            links: document["definition"]["linkSupport"] == true,
        }
    }
}

/// 語がなければ `null`。
pub fn answer(pointed: &Pointed) -> Result<Answer, ResponseError> {
    let locale = pointed.client.locale;
    let Some(found) = definitions(&pointed.origin(), pointed.offset) else {
        return Answer::new(Value::Null, locale);
    };
    let mut places = Places::new(pointed.snapshot, pointed.client);
    let targets = found.targets.iter().filter_map(|target| {
        let ranges = places.ranges(&target.path, &[target.range, target.name_range])?;
        let [range, name_range] = ranges[..] else {
            return None;
        };
        Some((pointed.snapshot.uri(&target.path)?, range, name_range))
    });
    let targets: Vec<_> = targets.collect();
    let targets = targets.into_iter();
    if !pointed.client.definition.links {
        let locations = targets.map(|(uri, range, _)| Location::new(uri, range));
        return Answer::new(Each(locations), locale);
    }
    let origin = pointed.range(found.origin);
    let links = targets.map(
        |(target_uri, target_range, target_selection_range)| LocationLink {
            origin_selection_range: Some(origin),
            target_uri,
            target_range,
            target_selection_range,
        },
    );
    Answer::new(Each(links), locale)
}
