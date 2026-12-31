//! 名前の変更への答え。

use std::sync::atomic::AtomicBool;

use lsp_server::{ErrorCode, ResponseError};
use lsp_types::{
    DocumentChanges, OneOf, OptionalVersionedTextDocumentIdentifier, TextDocumentEdit, TextEdit,
    WorkspaceEdit,
};
use serde_json::Value;

use super::pointed::Pointed;
use super::query::{Answer, error};
use super::references::ranges;
use crate::rename;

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

/// 変えられる名前の範囲。なければ `null`。
pub fn prepare(pointed: &Pointed) -> Result<Answer, ResponseError> {
    let target = rename::target(&pointed.tree, pointed.offset);
    let range = target.map(|target| pointed.range(target.range));
    Answer::new(range, pointed.client.locale)
}

/// 変えられるものがなければ `null`。
pub fn rename(
    pointed: &Pointed,
    new: &str,
    cancelled: &AtomicBool,
) -> Result<Answer, ResponseError> {
    let (client, snapshot) = (pointed.client, pointed.snapshot);
    let locale = client.locale;
    let Some(target) = rename::target(&pointed.tree, pointed.offset) else {
        return Answer::new(Value::Null, locale);
    };
    rename::check(target.kind, new)
        .map_err(|refusal| error(ErrorCode::RequestFailed, &refusal.text(locale)))?;
    // 取り消された要求の答えは、捨てられる。
    let found = rename::rename(&pointed.origin(), target, pointed.offset, cancelled);
    let Some(found) = found else {
        return Answer::new(Value::Null, locale);
    };
    let documents = found.iter().filter_map(|file| {
        let ranges = ranges(client, &file.source, &file.ranges).into_iter();
        let edits = ranges.map(|range| TextEdit::new(range, new.to_owned()));
        Some((&file.path, snapshot.uri(&file.path)?, edits))
    });
    if !client.document_changes {
        let changes = documents.map(|(_, uri, edits)| (uri, edits.collect()));
        return Answer::new(WorkspaceEdit::new(changes.collect()), locale);
    }
    let edits = documents.map(|(path, uri, edits)| TextDocumentEdit {
        text_document: OptionalVersionedTextDocumentIdentifier {
            uri,
            // 開いていなければ `null` で、ディスクの内容を指す。
            version: snapshot
                .documents
                .get(&**path)
                .map(|document| document.version),
        },
        edits: edits.map(OneOf::Left).collect(),
    });
    let edit = WorkspaceEdit {
        document_changes: Some(DocumentChanges::Edits(edits.collect())),
        ..WorkspaceEdit::default()
    };
    Answer::new(edit, locale)
}
