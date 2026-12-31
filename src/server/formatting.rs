// Ported from bash-language-server (MIT, Copyright (c) 2018 Mads Hartmann): server/src/server.ts @ e80ae931e3c85188594d8c2600036d62d3dec245
//! 整形への答え。編集は [`crate::formatting`] が作る。

use std::path::Path;
use std::sync::atomic::AtomicBool;

use lsp_server::{ErrorCode, ResponseError};
use lsp_types::{FormattingOptions, TextEdit};
use serde_json::Value;

use super::position::Positions;
use super::query::{Answer, Client, Each, Snapshot, error};
use crate::external::shfmt::{Indent, Unformatted};
use crate::formatting::format;
use crate::locale::localized;

/// ファイル `path` を整形する編集。整形しなければ `null`。
///
/// 絵文字の片側だけが残る文書も、整形しない。相手の文書の片側が `U+FFFD` に変わる。
///
/// # Errors
///
/// shfmt を動かせないとき。shfmt がないことと構文の誤りは、保存のたびに起こりうるので、誤りとしない。
pub fn answer(
    snapshot: &Snapshot,
    path: &Path,
    options: &FormattingOptions,
    client: Client,
    cancelled: &AtomicBool,
) -> Result<Answer, ResponseError> {
    let nothing = || Answer::new(Value::Null, client.locale);
    let Some(document) = snapshot.documents.get(path) else {
        return nothing();
    };
    if snapshot.has_halves(path) {
        return nothing();
    }
    let source = document.text.as_str();
    let indent = if options.insert_spaces {
        Indent::Spaces(options.tab_size)
    } else {
        Indent::Tabs
    };
    // `file:` でない文書の名前は、絶対パスにならない。
    let file = path.is_absolute().then_some(path);
    let (settings, tools) = (&snapshot.settings, &snapshot.tools);
    let edits = match format(source, file, indent, settings, tools, cancelled) {
        Ok(edits) => edits,
        Err(cause) => match message(&cause, client) {
            Some(message) => return Err(error(ErrorCode::RequestFailed, &message)),
            None => return nothing(),
        },
    };
    let ends = edits.iter();
    let ends = ends.flat_map(|edit| [edit.range.start, edit.range.end]);
    let positions = Positions::new(client.encoding, source.as_bytes(), ends.collect());
    let edits = edits.iter().map(|edit| TextEdit {
        range: positions.range(edit.range),
        new_text: edit.text.clone(),
    });
    Answer::new(Each(edits), client.locale)
}

/// 利用者に知らせること。
fn message(cause: &Unformatted, client: Client) -> Option<String> {
    Some(match cause {
        Unformatted::Unavailable | Unformatted::Syntax | Unformatted::Cancelled => return None,
        Unformatted::TimedOut => localized!(
            client.locale,
            "shfmt took too long",
            "shfmt が時間内に終わらなかった"
        ),
        Unformatted::TooLarge => localized!(
            client.locale,
            "The output of shfmt is too large",
            "shfmt の結果が大きすぎる"
        ),
        Unformatted::Failed(cause) => localized!(
            client.locale,
            "shfmt failed: {cause}",
            "shfmt で整形できなかった: {cause}"
        ),
    })
}
