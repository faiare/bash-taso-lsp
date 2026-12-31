//! 参照と、同じ名前の強調への答え。

use std::sync::atomic::AtomicBool;

use lsp_server::ResponseError;
use serde_json::json;

use super::pointed::Pointed;
use super::query::Answer;

pub fn list(
    pointed: &Pointed,
    _include_declaration: bool,
    _cancelled: &AtomicBool,
) -> Result<Answer, ResponseError> {
    // UNPORTED(P1)
    Answer::new(json!([]), pointed.client.locale)
}

pub fn highlights(pointed: &Pointed) -> Result<Answer, ResponseError> {
    // UNPORTED(P1)
    Answer::new(json!([]), pointed.client.locale)
}
