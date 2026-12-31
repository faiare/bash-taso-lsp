//! 診断への答え。

use std::path::Path;
use std::sync::atomic::AtomicBool;

use lsp_server::ResponseError;
use lsp_types::{Diagnostic, DiagnosticTag};
use serde_json::{Value, json};

use super::query::{Answer, Client, Snapshot, includes};

/// 相手の受け取れるもの。
#[derive(Clone, Copy)]
pub struct Support {
    /// 使われていない所と、非推奨の所の印を受け取る。
    pub unnecessary: bool,
    pub deprecated: bool,
    /// 誤りの説明の URL を受け取る。
    pub code_description: bool,
}

impl Support {
    /// `document` は、相手の `textDocument` の宣言。pull の宣言になければ、push の宣言を見る。
    pub fn new(document: &Value) -> Self {
        let pull = &document["diagnostic"];
        let push = &document["publishDiagnostics"];
        let accepts = |tag: DiagnosticTag| {
            let tag = json!(tag);
            [pull, push]
                .iter()
                .any(|declared| includes(&declared["tagSupport"]["valueSet"], &tag))
        };
        Self {
            unnecessary: accepts(DiagnosticTag::UNNECESSARY),
            deprecated: accepts(DiagnosticTag::DEPRECATED),
            code_description: [pull, push]
                .iter()
                .any(|declared| declared["codeDescriptionSupport"] == true),
        }
    }
}

/// ファイル `path` の誤りすべて。
pub fn answer(
    _snapshot: &Snapshot,
    _path: &Path,
    client: Client,
    _cancelled: &AtomicBool,
) -> Result<Answer, ResponseError> {
    // UNPORTED(P4)
    let support = client.diagnostics;
    let _ = (
        support.unnecessary,
        support.deprecated,
        support.code_description,
    );
    Answer::new(full(&[]), client.locale)
}

/// 誤りの一覧の全体を渡す答え。
pub fn full(items: &[Diagnostic]) -> Value {
    json!({ "kind": "full", "items": items })
}
