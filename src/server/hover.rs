//! ホバーへの答え。中身は [`crate::hover`] が作る。

use std::sync::atomic::AtomicBool;

use lsp_server::ResponseError;
use lsp_types::{Hover, HoverContents, MarkupContent, MarkupKind};
use serde_json::Value;

use super::pointed::Pointed;
use super::query::Answer;
use crate::hover::{Request, hover};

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
pub fn answer(pointed: &Pointed, cancelled: &AtomicBool) -> Result<Answer, ResponseError> {
    let client = pointed.client;
    let markdown = client.hover.markdown;
    let request = Request {
        origin: pointed.origin(),
        offset: pointed.offset,
        tools: &pointed.snapshot.tools,
        endpoint: &pointed.snapshot.settings.explainshell_endpoint,
        markdown,
    };
    let found = hover(&request, cancelled).map(|text| Hover {
        contents: HoverContents::Markup(markup(text, markdown)),
        range: None,
    });
    Answer::new(found, client.locale)
}
