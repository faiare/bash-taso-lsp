//! ホバーへの答え。

use std::sync::atomic::AtomicBool;

use lsp_server::ResponseError;
use lsp_types::{MarkupContent, MarkupKind};
use serde_json::Value;

use super::pointed::Pointed;
use super::query::Answer;

/// 相手の受け取れるもの。
#[derive(Clone, Copy)]
pub struct Support {
    pub markdown: bool,
}

impl Support {
    /// `document` は、相手の `textDocument` の宣言。
    pub fn new(document: &Value) -> Self {
        Self {
            markdown: prefers_markdown(&document["hover"]["contentFormat"]),
        }
    }
}

/// 形式は、相手の望む順に並んでいる。
pub fn prefers_markdown(formats: &Value) -> bool {
    formats[0] == "markdown"
}

pub fn markup(value: String, markdown: bool) -> MarkupContent {
    let kind = if markdown {
        MarkupKind::Markdown
    } else {
        MarkupKind::PlainText
    };
    MarkupContent { kind, value }
}

/// 伝えることがなければ `null`。
pub fn answer(pointed: &Pointed, _cancelled: &AtomicBool) -> Result<Answer, ResponseError> {
    // UNPORTED(P3)
    let _ = markup(String::new(), pointed.client.hover.markdown);
    Answer::new(Value::Null, pointed.client.locale)
}
