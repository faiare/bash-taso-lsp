// Ported from bash-language-server (MIT, Copyright (c) 2018 Mads Hartmann): server/src/analyser.ts @ e80ae931e3c85188594d8c2600036d62d3dec245
//! 定義。

use std::path::Path;
use std::sync::Arc;

use crate::origin::{Origin, symbol_at, word_at};
use crate::text::TextRange;

/// 尋ねられた所と、その定義。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Definitions {
    /// 尋ねられた語か、`source` の命令。
    pub origin: TextRange,
    pub targets: Vec<Target>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub path: Arc<Path>,
    /// 代入や定義の全体。ファイルそのものを指すときは、先頭。
    pub range: TextRange,
    /// `range` の中の、名前。
    pub name_range: TextRange,
}

/// `offset` の語の定義。`source` の命令の上では、読み込むファイル。語がなければ `None`。
#[must_use]
pub fn definitions(origin: &Origin, offset: u32) -> Option<Definitions> {
    let word = word_at(origin.tree, offset)?;
    let summary = origin.index.file(origin.path);
    let mut sources = summary.into_iter().flat_map(|summary| &summary.sources);
    let sourced = sources.find_map(|source| {
        let target = source.target.as_ref()?;
        source
            .range
            .touches(offset)
            .then_some((source.range, target))
    });
    if let Some((range, target)) = sourced {
        let start = TextRange::default();
        return Some(Definitions {
            origin: range,
            targets: vec![Target {
                path: target.clone(),
                range: start,
                name_range: start,
            }],
        });
    }
    let pointed = symbol_at(origin.tree, offset).map(|pointed| pointed.range);
    let declared = origin.declared(word, offset).into_iter();
    let targets = declared.map(|visible| Target {
        path: visible.path,
        range: visible.symbol.range,
        name_range: visible.symbol.name_range,
    });
    Some(Definitions {
        origin: pointed.unwrap_or_else(|| origin.tree.node_at(offset).range()),
        targets: targets.collect(),
    })
}
