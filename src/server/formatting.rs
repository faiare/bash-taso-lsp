//! 整形への答え。

use std::path::Path;
use std::sync::atomic::AtomicBool;

use lsp_server::ResponseError;
use lsp_types::FormattingOptions;
use serde_json::Value;

use super::query::{Answer, Client, Snapshot};

/// ファイル `path` を整形する編集。整形しなければ `null`。
pub fn answer(
    snapshot: &Snapshot,
    path: &Path,
    _options: &FormattingOptions,
    client: Client,
    _cancelled: &AtomicBool,
) -> Result<Answer, ResponseError> {
    // UNPORTED(P5)
    let _ = snapshot.has_halves(path);
    Answer::new(Value::Null, client.locale)
}
