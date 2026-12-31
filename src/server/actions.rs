//! コードアクションへの答え。

use std::path::Path;
use std::sync::atomic::AtomicBool;

use lsp_server::ResponseError;
use lsp_types::{CodeActionKind, Range, TextDocumentIdentifier, Uri};
use serde_json::{Value, json};

use super::query::{Answer, Client, Snapshot};

/// 相手の受け取れるもの。
#[derive(Clone, Copy)]
pub struct Support {
    /// `Command` でなく、`CodeAction` を受け取る。
    pub literals: bool,
    /// いちばん勧める直し方の印を受け取る。
    pub preferred: bool,
}

impl Support {
    /// `document` は、相手の `textDocument` の宣言。
    pub fn new(document: &Value) -> Self {
        let actions = &document["codeAction"];
        Self {
            literals: actions["codeActionLiteralSupport"].is_object(),
            preferred: actions["isPreferredSupport"] == true,
        }
    }
}

/// 尋ねられたこと。
#[derive(Clone)]
pub struct Asked {
    pub range: Range,
    /// 望む種類。なければ、どれでもよい。
    only: Option<Vec<String>>,
    /// 相手の知っている誤り。返すときに変わらないように、届いたままの形で持つ。
    pub diagnostics: Vec<Value>,
}

impl Asked {
    /// `lsp-types` は 3.17 までで、3.18 の診断の値を断ることがあるので、要る項目だけを読む。
    pub fn read(params: &Value) -> serde_json::Result<(Uri, Self)> {
        let document: TextDocumentIdentifier =
            serde_json::from_value(params["textDocument"].clone())?;
        let context = &params["context"];
        let asked = Self {
            range: serde_json::from_value(params["range"].clone())?,
            only: serde_json::from_value(context["only"].clone())?,
            diagnostics: serde_json::from_value(context["diagnostics"].clone())?,
        };
        Ok((document.uri, asked))
    }

    /// 種類は `.` で区切った階層で、上のものは下のものを含む。空の種類は、すべてを含む。
    pub fn wants_fixes(&self) -> bool {
        let quick_fix = CodeActionKind::QUICKFIX;
        self.only.as_ref().is_none_or(|only| {
            let mut only = only.iter();
            only.any(|wanted| wanted.is_empty() || wanted == quick_fix.as_str())
        })
    }
}

/// `CodeAction` を受け取れない相手には、返せるものがない。
pub fn options() -> Value {
    json!({ "codeActionKinds": [CodeActionKind::QUICKFIX] })
}

/// ファイル `path` への提案。
pub fn answer(
    _snapshot: &Snapshot,
    _path: &Path,
    client: Client,
    asked: &Asked,
    _cancelled: &AtomicBool,
) -> Result<Answer, ResponseError> {
    // UNPORTED(P4)
    let _ = (
        asked.wants_fixes(),
        asked.range,
        &asked.diagnostics,
        client.actions.preferred,
    );
    Answer::new(json!([]), client.locale)
}
