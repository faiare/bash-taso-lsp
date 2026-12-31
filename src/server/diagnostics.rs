//! 診断への答え。誤りは [`crate::diagnostics`] と [`crate::external::shellcheck`] が見つける。

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use lsp_server::ResponseError;
use lsp_types::{CodeDescription, Diagnostic, DiagnosticSeverity, DiagnosticTag, NumberOrString};
use serde_json::{Value, json};

use super::position::Positions;
use super::query::{Answer, Client, Snapshot, includes};
use crate::diagnostics::{Severity, unresolved_sources};
use crate::external::shellcheck::{Finding, Request};
use crate::sources::Sources as _;
use crate::syntax::Tree;

/// 相手の受け取れるもの。
#[derive(Clone, Copy)]
pub struct Support {
    /// 使われていない所の印を受け取る。
    pub unnecessary: bool,
    /// 誤りの説明の URL を受け取る。
    pub code_description: bool,
}

impl Support {
    /// `document` は、相手の `textDocument` の宣言。pull の宣言になければ、push の宣言を見る。
    pub fn new(document: &Value) -> Self {
        let pull = &document["diagnostic"];
        let push = &document["publishDiagnostics"];
        let unnecessary = json!(DiagnosticTag::UNNECESSARY);
        Self {
            unnecessary: [pull, push]
                .iter()
                .any(|declared| includes(&declared["tagSupport"]["valueSet"], &unnecessary)),
            code_description: [pull, push]
                .iter()
                .any(|declared| declared["codeDescriptionSupport"] == true),
        }
    }
}

/// ShellCheck の誤りを見つけたものの名前。
pub const SHELLCHECK: &str = "shellcheck";

/// ファイル `path` の誤りすべて。
pub fn answer(
    snapshot: &Snapshot,
    path: &Path,
    client: Client,
    cancelled: &AtomicBool,
) -> Result<Answer, ResponseError> {
    let Some(tree) = snapshot.tree(path) else {
        return Answer::new(full(&[]), client.locale);
    };
    let (settings, folders) = (&snapshot.settings, &snapshot.folders);
    let mut found = unresolved_sources(path, &tree, settings, folders, cancelled);
    let findings = findings(snapshot, path, &tree, cancelled);
    found.extend(findings.iter().map(Into::into));
    let ends = found.iter();
    let ends = ends.flat_map(|diagnostic| [diagnostic.range.start, diagnostic.range.end]);
    let positions = Positions::new(client.encoding, tree.source.as_bytes(), ends.collect());
    let support = client.diagnostics;
    let found = found.into_iter().map(|diagnostic| Diagnostic {
        range: positions.range(diagnostic.range),
        severity: Some(match diagnostic.severity {
            Severity::Error => DiagnosticSeverity::ERROR,
            Severity::Warning => DiagnosticSeverity::WARNING,
            Severity::Information => DiagnosticSeverity::INFORMATION,
            Severity::Hint => DiagnosticSeverity::HINT,
        }),
        code: diagnostic
            .code
            .map(|code| NumberOrString::String(name(code))),
        code_description: diagnostic
            .code
            .filter(|_| support.code_description)
            .and_then(description),
        source: Some(match diagnostic.code {
            Some(_) => SHELLCHECK.into(),
            None => env!("CARGO_PKG_NAME").into(),
        }),
        message: diagnostic.message,
        tags: (diagnostic.is_unnecessary && support.unnecessary)
            .then(|| vec![DiagnosticTag::UNNECESSARY]),
        ..Diagnostic::default()
    });
    Answer::new(full(&found.collect::<Vec<_>>()), client.locale)
}

/// `path` の内容 `tree` に、ShellCheck が見つけたこと。診断とコードアクションが、同じ控えを使う。
pub fn findings(
    snapshot: &Snapshot,
    path: &Path,
    tree: &Tree,
    cancelled: &AtomicBool,
) -> Arc<[Finding]> {
    let request = Request::new(path, &tree.source, &snapshot.settings, &snapshot.folders);
    let document = snapshot.documents.get(path);
    let edited = document.and_then(|document| document.edited);
    let shellcheck = &snapshot.tools.shellcheck;
    let found = request.and_then(|request| shellcheck.check(path, &request, edited, cancelled));
    found.unwrap_or_default()
}

/// 規則の名前。
pub fn name(code: u32) -> String {
    format!("SC{code}")
}

/// 規則の説明の URL。
fn description(code: u32) -> Option<CodeDescription> {
    let href = format!("https://www.shellcheck.net/wiki/{}", name(code));
    Some(CodeDescription {
        href: href.parse().ok()?,
    })
}

/// 誤りの一覧の全体を渡す答え。
pub fn full(items: &[Diagnostic]) -> Value {
    json!({ "kind": "full", "items": items })
}
