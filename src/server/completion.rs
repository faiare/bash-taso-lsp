//! 補完への答え。候補は [`crate::completion`] が選ぶ。

use std::sync::atomic::AtomicBool;

use lsp_server::ResponseError;
use lsp_types::{
    CompletionItem, CompletionItemKind, CompletionTextEdit, Documentation, InsertTextFormat,
    TextEdit,
};
use serde_json::{Value, json};

use super::hover::{markup, prefers_markdown};
use super::pointed::Pointed;
use super::query::{Answer, Client, Each, Snapshot, includes};
use crate::completion::{BUILTINS, Item, RESERVED_WORDS, Request, Snippet, complete};
use crate::declarations::SymbolKind;
use crate::describe::{describe, fenced};
use crate::documentation::documentation;

/// 打つと候補を開く文字。名前の文字では、相手が自分で開く。
const TRIGGERS: [&str; 3] = ["$", "{", "-"];

/// 後から [`resolve`] で説明を足せる候補の、`data`。
const DOCUMENTED: &str = "documented";

/// 相手の受け取れる候補。
#[derive(Clone, Copy)]
pub struct Support {
    pub snippets: bool,
    pub markdown: bool,
    /// 説明を `completionItem/resolve` で足してよい。
    late_documentation: bool,
    /// `Reference` より後に加わった種類を知っている。
    every_kind: bool,
}

impl Support {
    /// `document` は、相手の `textDocument` の宣言。
    pub fn new(document: &Value) -> Self {
        let completion = &document["completion"];
        let item = &completion["completionItem"];
        let late = &item["resolveSupport"]["properties"];
        Self {
            snippets: item["snippetSupport"] == true,
            markdown: prefers_markdown(&item["documentationFormat"]),
            // 何も宣言していない相手は、説明を後から受け取れる。
            late_documentation: !late.is_array() || includes(late, &json!("documentation")),
            every_kind: completion["completionItemKind"]["valueSet"].is_array(),
        }
    }
}

pub fn options() -> Value {
    json!({ "resolveProvider": true, "triggerCharacters": TRIGGERS })
}

pub fn answer(pointed: &Pointed, cancelled: &AtomicBool) -> Result<Answer, ResponseError> {
    let snapshot = pointed.snapshot;
    let support = pointed.client.completion;
    let origin = pointed.origin();
    let request = Request {
        origin,
        offset: pointed.offset,
        tools: &snapshot.tools,
        folders: &snapshot.folders,
        snippets: support.snippets,
    };
    let mut found = complete(&request, cancelled);
    if snapshot.has_halves(pointed.path) {
        // 関数の名前には、どんな文字も使える。
        found
            .items
            .retain(|item| !item.label().contains('\u{FFFD}'));
    }
    let range = pointed.range(found.range);
    let items = found.items.iter().map(|item| {
        let text = match item {
            // このファイルのものは、見れば分かる。
            Item::Symbol(visible) if *visible.path != *pointed.path => {
                Some(describe(&origin, visible, support.markdown))
            }
            Item::Snippet(snippet) => Some(about(snippet, support.markdown)),
            _ => None,
        };
        let is_documented = matches!(
            item,
            Item::ReservedWord(_) | Item::Command(_) | Item::Builtin(_)
        );
        let snippet = match item {
            Item::Snippet(snippet) => Some(snippet.body),
            _ => None,
        };
        let new_text = snippet.unwrap_or(item.label()).to_owned();
        CompletionItem {
            label: item.label().to_owned(),
            kind: Some(kind(item, support.every_kind)),
            documentation: text
                .map(|text| Documentation::MarkupContent(markup(text, support.markdown))),
            insert_text_format: snippet.map(|_| InsertTextFormat::SNIPPET),
            text_edit: Some(CompletionTextEdit::Edit(TextEdit { range, new_text })),
            data: (is_documented && support.late_documentation).then(|| json!(DOCUMENTED)),
            ..CompletionItem::default()
        }
    });
    Answer::new(Each(items), pointed.client.locale)
}

/// `every_kind` でない相手は、`Reference` までの種類しか知らない。
fn kind(item: &Item, every_kind: bool) -> CompletionItemKind {
    match item {
        Item::ReservedWord(_) => CompletionItemKind::KEYWORD,
        Item::Symbol(visible) => match visible.symbol.kind {
            SymbolKind::Function => CompletionItemKind::FUNCTION,
            SymbolKind::Variable => CompletionItemKind::VARIABLE,
        },
        Item::Command(_) | Item::Builtin(_) => CompletionItemKind::FUNCTION,
        Item::Option(_) if every_kind => CompletionItemKind::CONSTANT,
        Item::Option(_) => CompletionItemKind::VALUE,
        Item::Snippet(_) => CompletionItemKind::SNIPPET,
    }
}

/// スニペットの説明。
fn about(snippet: &Snippet, markdown: bool) -> String {
    let about = format!("{} ({})", snippet.about, env!("CARGO_PKG_NAME"));
    if markdown {
        let (about, body) = (fenced("man", &about), fenced("bash", snippet.body));
        format!("{about}\n{body}")
    } else {
        format!("{about}\n\n{}", snippet.body)
    }
}

/// 候補に説明を足す。
///
/// ほかの項目は変えてはいけない。`lsp-types` の知らない項目も落とさないよう、届いたままの形で扱う。
pub fn resolve(
    snapshot: &Snapshot,
    item: &Value,
    client: Client,
    cancelled: &AtomicBool,
) -> Result<Answer, ResponseError> {
    let support = client.completion;
    let word = item["label"].as_str().unwrap_or_default();
    let is_known = || {
        BUILTINS.contains(&word)
            || RESERVED_WORDS.contains(&word)
            || snapshot.tools.executables.names().contains(word)
    };
    let text = (support.late_documentation && item["data"] == DOCUMENTED && is_known())
        .then(|| documentation(&snapshot.tools, word, cancelled))
        .flatten();
    let Some(text) = text else {
        return Answer::new(item, client.locale);
    };
    let text = if support.markdown {
        fenced("man", &text)
    } else {
        text.to_string()
    };
    let mut item = item.clone();
    item["documentation"] = json!(markup(text, support.markdown));
    Answer::new(item, client.locale)
}
