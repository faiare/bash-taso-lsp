//! 補完への答え。

use std::sync::atomic::AtomicBool;

use lsp_server::ResponseError;
use serde_json::{Value, json};

use super::hover::prefers_markdown;
use super::pointed::Pointed;
use super::query::{Answer, Client, Snapshot};

/// 打つと候補を開く文字。名前の文字では、相手が自分で開く。
const TRIGGERS: [&str; 3] = ["$", "{", "-"];

/// 相手の受け取れる候補。
#[derive(Clone, Copy)]
pub struct Support {
    pub snippets: bool,
    pub markdown: bool,
}

impl Support {
    /// `document` は、相手の `textDocument` の宣言。
    pub fn new(document: &Value) -> Self {
        let item = &document["completion"]["completionItem"];
        Self {
            snippets: item["snippetSupport"] == true,
            markdown: prefers_markdown(&item["documentationFormat"]),
        }
    }
}

pub fn options() -> Value {
    json!({ "resolveProvider": true, "triggerCharacters": TRIGGERS })
}

pub fn answer(pointed: &Pointed, _cancelled: &AtomicBool) -> Result<Answer, ResponseError> {
    // UNPORTED(P2)
    let support = pointed.client.completion;
    let _ = (support.snippets, support.markdown);
    Answer::new(json!([]), pointed.client.locale)
}

/// 候補に説明を足す。
///
/// ほかの項目は変えてはいけない。`lsp-types` の知らない項目も落とさないよう、届いたままの形で扱う。
pub fn resolve(
    _snapshot: &Snapshot,
    item: &Value,
    client: Client,
    _cancelled: &AtomicBool,
) -> Result<Answer, ResponseError> {
    // UNPORTED(P2)
    Answer::new(item, client.locale)
}
