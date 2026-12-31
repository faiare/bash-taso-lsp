//! 定義への答え。

use lsp_server::ResponseError;
use serde_json::{Value, json};

use super::pointed::Pointed;
use super::query::Answer;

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

pub fn answer(pointed: &Pointed) -> Result<Answer, ResponseError> {
    // UNPORTED(P1)
    let _ = pointed.client.definition.links;
    Answer::new(json!([]), pointed.client.locale)
}
