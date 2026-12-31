//! 名前の変更への答え。

use std::sync::atomic::AtomicBool;

use lsp_server::ResponseError;
use serde_json::Value;

use super::pointed::Pointed;
use super::query::Answer;

/// 相手の受け取れるもの。
#[derive(Clone, Copy)]
pub struct Support {
    /// 変える前に、変えられるかを尋ねる。
    pub prepares: bool,
}

impl Support {
    /// `document` は、相手の `textDocument` の宣言。
    pub fn new(document: &Value) -> Self {
        Self {
            prepares: document["rename"]["prepareSupport"] == true,
        }
    }
}

pub fn prepare(pointed: &Pointed) -> Result<Answer, ResponseError> {
    // UNPORTED(P1)
    Answer::new(Value::Null, pointed.client.locale)
}

pub fn rename(
    pointed: &Pointed,
    _new: &str,
    _cancelled: &AtomicBool,
) -> Result<Answer, ResponseError> {
    // UNPORTED(P1)
    let _ = pointed.client.document_changes;
    Answer::new(Value::Null, pointed.client.locale)
}
