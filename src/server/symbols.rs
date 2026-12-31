//! 文書のシンボルと、名前による検索への答え。

use std::path::Path;
use std::sync::atomic::AtomicBool;

use lsp_server::ResponseError;
use serde_json::{Value, json};

use super::query::{Answer, Client, Snapshot};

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

/// ファイル `path` の宣言。
pub fn document(
    _snapshot: &Snapshot,
    _path: &Path,
    client: Client,
) -> Result<Answer, ResponseError> {
    // UNPORTED(P1)
    let _ = client.symbols.nests;
    Answer::new(json!([]), client.locale)
}

/// 知っているファイルの、`query` に合う宣言。
pub fn search(
    _snapshot: &Snapshot,
    _query: &str,
    client: Client,
    _cancelled: &AtomicBool,
) -> Result<Answer, ResponseError> {
    // UNPORTED(P1)
    Answer::new(json!([]), client.locale)
}
