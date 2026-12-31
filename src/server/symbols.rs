//! 文書のシンボルと、名前による検索への答え。

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use lsp_server::ResponseError;
use lsp_types::{Location, Range, SymbolInformation, SymbolKind, Uri};
use rayon::prelude::*;
use serde::{Serialize, Serializer};
use serde_json::{Value, json};

use super::position::Positions;
use super::query::{Answer, Client, Each, Snapshot};
use crate::declarations::{self, Symbol};
use crate::sources::Sources as _;
use crate::symbols::{self, Item, declared, outline};

/// 相手の受け取れるもの。
#[derive(Clone, Copy)]
pub struct Support {
    /// 入れ子で受け取る。
    pub nests: bool,
}

impl Support {
    /// `document` と `workspace` は、相手の `textDocument` と `workspace` の宣言。
    pub fn new(document: &Value, _workspace: &Value) -> Self {
        Self {
            nests: document["documentSymbol"]["hierarchicalDocumentSymbolSupport"] == true,
        }
    }
}

/// ファイル `path` の宣言。読めなければ空。
pub fn document(snapshot: &Snapshot, path: &Path, client: Client) -> Result<Answer, ResponseError> {
    let (Some(tree), Some(uri)) = (snapshot.tree(path), snapshot.uri(path)) else {
        return Answer::new(json!([]), client.locale);
    };
    let symbols = declared(&tree);
    let positions = positions(client, &tree.source, symbols.iter());
    if client.symbols.nests {
        let items = outline(symbols);
        let nested = Nested {
            items: &items,
            positions: &positions,
        };
        return Answer::new(nested, client.locale);
    }
    let flat = symbols
        .iter()
        .map(|symbol| information(symbol, &uri, &positions));
    Answer::new(Each(flat), client.locale)
}

/// 知っているファイルの、`query` に合う宣言。
pub fn search(
    snapshot: &Snapshot,
    query: &str,
    client: Client,
    cancelled: &AtomicBool,
) -> Result<Answer, ResponseError> {
    // 取り消された要求の答えは、捨てられる。
    let Some(matched) = symbols::search(&snapshot.index, query, cancelled) else {
        return Answer::new(Value::Null, client.locale);
    };
    let files = matched.into_par_iter().filter_map(|mut file| {
        if cancelled.load(Ordering::Relaxed) {
            return None;
        }
        let (uri, source) = (snapshot.uri(file.path)?, snapshot.text(file.path)?);
        // 索引を作った後に、ディスクの中身が変わっていることがある。
        file.symbols
            .retain(|symbol| symbol.name_range.of(&source) == &*symbol.name);
        let positions = positions(client, &source, file.symbols.iter().copied());
        Some((uri, positions, file.symbols))
    });
    let files: Vec<_> = files.collect();
    let found = files.iter().flat_map(|(uri, positions, symbols)| {
        let symbols = symbols.iter();
        symbols.map(move |symbol| information(symbol, uri, positions))
    });
    Answer::new(Each(found), client.locale)
}

/// `symbols` の範囲を、まとめて変換したもの。
fn positions<'a>(
    client: Client,
    source: &str,
    symbols: impl Iterator<Item = &'a Symbol>,
) -> Positions {
    let ranges = symbols.flat_map(|symbol| [symbol.range, symbol.name_range]);
    let ends = ranges.flat_map(|range| [range.start, range.end]);
    Positions::new(client.encoding, source.as_bytes(), ends.collect())
}

/// どの相手も知っている種類だけを使う。
fn kind(symbol: &Symbol) -> SymbolKind {
    match symbol.kind {
        declarations::SymbolKind::Function => SymbolKind::FUNCTION,
        declarations::SymbolKind::Variable => SymbolKind::VARIABLE,
    }
}

fn information(symbol: &Symbol, uri: &Uri, positions: &Positions) -> SymbolInformation {
    #[expect(deprecated, reason = "使わない項目も書かないと作れない")]
    SymbolInformation {
        name: symbol.name.to_string(),
        kind: kind(symbol),
        tags: None,
        deprecated: None,
        location: Location::new(uri.clone(), positions.range(symbol.range)),
        container_name: symbol.container.as_deref().map(str::to_owned),
    }
}

/// `DocumentSymbol` の配列。
struct Nested<'a> {
    items: &'a [Item],
    positions: &'a Positions,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Shown<'a> {
    name: &'a str,
    kind: SymbolKind,
    range: Range,
    selection_range: Range,
    #[serde(skip_serializing_if = "Option::is_none")]
    children: Option<Nested<'a>>,
}

impl Serialize for Nested<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let positions = self.positions;
        serializer.collect_seq(self.items.iter().map(|Item { symbol, children }| Shown {
            name: &symbol.name,
            kind: kind(symbol),
            range: positions.range(symbol.range),
            selection_range: positions.range(symbol.name_range),
            children: (!children.is_empty()).then_some(Nested {
                items: children,
                positions,
            }),
        }))
    }
}
