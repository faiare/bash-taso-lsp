//! コードアクションへの答え。直し方は [`crate::actions`] が見つける。

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::AtomicBool;

use lsp_server::ResponseError;
use lsp_types::{CodeActionKind, Range, TextDocumentIdentifier, Uri};
use serde::Deserialize as _;
use serde_json::{Value, json};

use super::diagnostics::{SHELLCHECK, findings, name};
use super::position::Positions;
use super::query::{Answer, Client, Snapshot};
use crate::actions::find;
use crate::sources::Sources as _;
use crate::text::TextRange;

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
    range: Range,
    /// 望む種類。なければ、どれでもよい。
    only: Option<Vec<String>>,
    /// 相手の知っている誤り。返すときに変わらないように、届いたままの形で持つ。
    diagnostics: Vec<Value>,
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
    fn wants_fixes(&self) -> bool {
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
    snapshot: &Snapshot,
    path: &Path,
    client: Client,
    asked: &Asked,
    cancelled: &AtomicBool,
) -> Result<Answer, ResponseError> {
    let nothing = || Answer::new(json!([]), client.locale);
    if !client.actions.literals || !asked.wants_fixes() {
        return nothing();
    }
    let (Some(tree), Some(uri)) = (snapshot.tree(path), snapshot.uri(path)) else {
        return nothing();
    };
    let offset = |position| client.encoding.at(&tree.source, position);
    let start = offset(asked.range.start);
    let range = TextRange::new(start, offset(asked.range.end).max(start));
    let findings = findings(snapshot, path, &tree, cancelled);
    let mut found = find(&tree, &findings, range, cancelled);
    if snapshot.has_halves(path) {
        // 片側だけの文字は `U+FFFD` として渡したので、直し方がそれを写していることがある。
        found.retain(|action| {
            let mut edits = action.edits.iter();
            !edits.any(|edit| edit.text.contains(char::REPLACEMENT_CHARACTER))
        });
    }
    let ends = found.iter().flat_map(|action| {
        let edits = action.edits.iter().map(|edit| edit.range);
        let ranges = edits.chain(action.fixes.iter().copied());
        ranges.flat_map(|range| [range.start, range.end])
    });
    let positions = Positions::new(client.encoding, tree.source.as_bytes(), ends.collect());
    let known = Known::new(&asked.diagnostics);
    let found = found.iter().map(|action| {
        let edits = action
            .edits
            .iter()
            .map(|edit| json!({ "range": positions.range(edit.range), "newText": edit.text }));
        let mut written = json!({
            "title": action.title,
            "kind": CodeActionKind::QUICKFIX,
            "edit": { "changes": { uri.as_str(): edits.collect::<Vec<_>>() } },
        });
        if client.actions.preferred && action.is_fix {
            written["isPreferred"] = json!(true);
        }
        let ranges = action.fixes.iter().map(|range| positions.range(*range));
        let fixed = known.fixed(action.code, ranges);
        if !fixed.is_empty() {
            written["diagnostics"] = json!(fixed);
        }
        written
    });
    Answer::new(found.collect::<Vec<_>>(), client.locale)
}

/// 相手の知っている、ShellCheck の誤り。規則の名前と範囲で引く。
struct Known<'a>(HashMap<(&'a str, Range), Vec<&'a Value>>);

impl<'a> Known<'a> {
    fn new(diagnostics: &'a [Value]) -> Self {
        let mut known: HashMap<_, Vec<&Value>> = HashMap::new();
        for diagnostic in diagnostics {
            let range = Range::deserialize(&diagnostic["range"]);
            if let (Some(code), Ok(range)) = (diagnostic["code"].as_str(), range)
                && diagnostic["source"] == SHELLCHECK
            {
                known.entry((code, range)).or_default().push(diagnostic);
            }
        }
        Self(known)
    }

    /// `ranges` にある、規則 `code` のもの。
    fn fixed(&self, code: u32, ranges: impl Iterator<Item = Range>) -> Vec<&'a Value> {
        let name = name(code);
        let mut seen = HashSet::new();
        let ranges = ranges.filter(|range| seen.insert(*range));
        let found = ranges.filter_map(|range| self.0.get(&(&*name, range)));
        found.flatten().copied().collect()
    }
}
