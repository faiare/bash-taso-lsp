//! 文書についての要求の、読み取りと答えの振り分け。答えの中身は、機能ごとのファイルに書く。

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use lsp_server::{ErrorCode, ResponseError};
use lsp_types::request::{
    CodeActionRequest, Completion, DocumentDiagnosticRequest, DocumentHighlightRequest,
    DocumentSymbolRequest, Formatting, GotoDefinition, HoverRequest, PrepareRenameRequest,
    References, Rename, Request, ResolveCompletionItem, WorkspaceSymbolRequest,
};
use lsp_types::{FormattingOptions, Position, TextDocumentPositionParams, Uri};
use serde::de::DeserializeOwned;
use serde::{Serialize, Serializer};
use serde_json::{Value, json};
use taso_lsp_base::text::Text;

use super::pointed::Pointed;
use super::position::Encoding;
use super::{
    actions, completion, definition, diagnostics, formatting, hover, references, rename, symbols,
    uri,
};
use crate::external::Tools;
use crate::folders::Folders;
use crate::index::Index;
use crate::locale::{Locale, localized};
use crate::project;
use crate::settings::Settings;
use crate::sources::Sources;
use crate::syntax::Tree;

/// 開いている文書。
pub struct Document {
    /// 相手の書いたままの URI。
    pub uri: Uri,
    /// 相手の付けた版。
    pub version: i32,
    /// `tree` の読んだ内容と、その中の片側だけの文字。編集は、これに当てる。
    pub text: Text,
    pub tree: Arc<Tree>,
    /// 最後に編集された時刻。開いたままなら `None`。
    pub edited: Option<Instant>,
}

/// ある時点の状態。変わらないので、別のスレッドに渡せる。
#[derive(Clone, Default)]
pub struct Snapshot {
    pub folders: Folders,
    pub settings: Arc<Settings>,
    pub index: Arc<Index>,
    /// 名前は [`uri::name`] で決める。
    pub documents: Arc<HashMap<PathBuf, Arc<Document>>>,
    pub tools: Arc<Tools>,
}

impl Sources for Snapshot {
    fn tree(&self, path: &Path) -> Option<Arc<Tree>> {
        match self.documents.get(path) {
            Some(document) => Some(document.tree.clone()),
            None => project::read_tree(path).map(Arc::new),
        }
    }

    fn text(&self, path: &Path) -> Option<Arc<str>> {
        match self.documents.get(path) {
            Some(document) => Some(document.tree.source.clone()),
            None => project::read(path).map(Into::into),
        }
    }
}

impl Snapshot {
    /// 開いていて、片側だけの文字（絵文字の片側など）が残っているか。
    ///
    /// 残っている間に、本文を写した編集を返すと、相手の文書の片側が `U+FFFD` に変わる。
    pub fn has_halves(&self, path: &Path) -> bool {
        let document = self.documents.get(path);
        document.is_some_and(|document| document.text.has_halves())
    }

    /// 文書の、相手に伝える URI。開いていれば、相手の書いたままのもの。
    pub fn uri(&self, path: &Path) -> Option<Uri> {
        match self.documents.get(path) {
            Some(document) => Some(document.uri.clone()),
            None => uri::from_path(path),
        }
    }
}

/// 相手の受け取れるもの。`initialize` で決まる。機能ごとのものは、その機能のファイルで読む。
#[derive(Clone, Copy)]
pub struct Client {
    /// 利用者に見せる文の言語。
    pub locale: Locale,
    pub encoding: Encoding,
    /// 編集を `documentChanges` で受け取る。
    pub document_changes: bool,
    pub actions: actions::Support,
    pub completion: completion::Support,
    pub definition: definition::Support,
    pub diagnostics: diagnostics::Support,
    pub hover: hover::Support,
    pub rename: rename::Support,
    pub symbols: symbols::Support,
}

impl Client {
    /// `params` は、`initialize` のパラメーターの、届いたままの形。
    pub fn new(params: &Value) -> Self {
        let capabilities = &params["capabilities"];
        let document = &capabilities["textDocument"];
        let workspace = &capabilities["workspace"];
        Self {
            locale: locale(params),
            encoding: Encoding::choose(&capabilities["general"]["positionEncodings"]),
            document_changes: workspace["workspaceEdit"]["documentChanges"] == true,
            actions: actions::Support::new(document),
            completion: completion::Support::new(document),
            definition: definition::Support::new(document),
            diagnostics: diagnostics::Support::new(document),
            hover: hover::Support::new(document),
            rename: rename::Support::new(document),
            symbols: symbols::Support::new(document, workspace),
        }
    }
}

/// `initialize` のパラメーターに書かれた、相手の画面の言語。
pub fn locale(params: &Value) -> Locale {
    params["locale"]
        .as_str()
        .map(Locale::of)
        .unwrap_or_default()
}

/// 配列 `list` に `value` があるか。
pub fn includes(list: &Value, value: &Value) -> bool {
    list.as_array().is_some_and(|list| list.contains(value))
}

/// 尋ねられたこと。
#[derive(Clone)]
pub enum Kind {
    Actions(actions::Asked),
    Completion(Position),
    Definition(Position),
    Diagnostics,
    Format(FormattingOptions),
    Highlight(Position),
    Hover(Position),
    Outline,
    PrepareRename(Position),
    /// 宣言も含めるか。
    References(Position, bool),
    /// 新しい名前。
    Rename(Position, String),
    /// 相手の送り返した候補。
    ResolveCompletion(Value),
    /// 名前による、知っているファイル全体の宣言の検索。
    Search(String),
}

#[derive(Clone)]
pub struct Query {
    pub kind: Kind,
    /// 尋ねられた文書。文書を指さない要求では空。
    pub path: PathBuf,
}

/// 要求を読んだ結果。
pub enum Asked {
    Query(Query),
    /// 調べるまでもなく決まった答え。
    Known(Value),
}

/// どのスレッドで答えるか。遅いものが、速いものを待たせないように分ける。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Lane {
    /// 構文木と索引だけで、すぐ答える。
    Quick,
    /// 多くのファイルを読む。
    Wide,
    /// 外部のコマンドを待つことがある。
    External,
    /// ShellCheck を待つ。メモリを多く使うので、同時に動かす数を絞る。
    Lint,
}

/// 変わったもの。
#[derive(Clone, Copy)]
pub enum Change<'a> {
    /// 開いている文書の内容。
    Document(&'a Path),
    /// ほかのファイルか、作業フォルダー。
    Files,
    Settings,
}

/// 要求を読む。扱わない要求なら `None`。
pub fn read(method: &str, params: Value) -> Option<Result<Asked, ResponseError>> {
    let about = |uri: &Uri, kind: Kind, unknown: Value| match uri::name(uri) {
        Some(path) => Asked::Query(Query { kind, path }),
        None => Asked::Known(unknown),
    };
    // 位置だけを尋ねる要求。ほかの項目は使わないので読まない。
    let at = |params: Value, kind: fn(Position) -> Kind| {
        read_params(params).map(|params: TextDocumentPositionParams| {
            about(
                &params.text_document.uri,
                kind(params.position),
                Value::Null,
            )
        })
    };
    Some(match method {
        CodeActionRequest::METHOD => match actions::Asked::read(&params) {
            Ok((uri, asked)) => Ok(about(&uri, Kind::Actions(asked), json!([]))),
            Err(cause) => Err(error(ErrorCode::InvalidParams, &cause.to_string())),
        },
        Completion::METHOD => at(params, Kind::Completion),
        // 相手の候補をそのまま返すので、候補に見えるかだけを確かめる。
        ResolveCompletionItem::METHOD => {
            if params["label"].is_string() {
                Ok(Asked::Query(Query {
                    kind: Kind::ResolveCompletion(params),
                    path: PathBuf::new(),
                }))
            } else {
                Err(error(ErrorCode::InvalidParams, "missing field `label`"))
            }
        }
        GotoDefinition::METHOD => at(params, Kind::Definition),
        // `null` では応えられない。
        DocumentDiagnosticRequest::METHOD => {
            parsed::<DocumentDiagnosticRequest>(params).map(|params| {
                let nothing = diagnostics::full(&[]);
                about(&params.text_document.uri, Kind::Diagnostics, nothing)
            })
        }
        DocumentHighlightRequest::METHOD => at(params, Kind::Highlight),
        DocumentSymbolRequest::METHOD => parsed::<DocumentSymbolRequest>(params)
            .map(|params| about(&params.text_document.uri, Kind::Outline, Value::Null)),
        Formatting::METHOD => parsed::<Formatting>(params).map(|params| {
            let kind = Kind::Format(params.options);
            about(&params.text_document.uri, kind, Value::Null)
        }),
        HoverRequest::METHOD => at(params, Kind::Hover),
        PrepareRenameRequest::METHOD => at(params, Kind::PrepareRename),
        References::METHOD => parsed::<References>(params).map(|params| {
            let place = params.text_document_position;
            let kind = Kind::References(place.position, params.context.include_declaration);
            about(&place.text_document.uri, kind, Value::Null)
        }),
        Rename::METHOD => parsed::<Rename>(params).map(|params| {
            let place = params.text_document_position;
            let kind = Kind::Rename(place.position, params.new_name);
            about(&place.text_document.uri, kind, Value::Null)
        }),
        WorkspaceSymbolRequest::METHOD => parsed::<WorkspaceSymbolRequest>(params).map(|params| {
            Asked::Query(Query {
                kind: Kind::Search(params.query),
                path: PathBuf::new(),
            })
        }),
        _ => return None,
    })
}

fn parsed<R: Request>(params: Value) -> Result<R::Params, ResponseError> {
    read_params(params)
}

fn read_params<T: DeserializeOwned>(params: Value) -> Result<T, ResponseError> {
    serde_json::from_value(params)
        .map_err(|cause| error(ErrorCode::InvalidParams, &cause.to_string()))
}

pub fn error(code: ErrorCode, message: &str) -> ResponseError {
    ResponseError {
        code: code as i32,
        message: message.into(),
        data: None,
    }
}

/// 答えの JSON の大きさの上限。
///
/// 超えたら、途中で切らずに断る。どこまで届いたかを、相手は知ることができない。
const MAX_ANSWER: usize = 100 << 20;

/// 要求への答え。[`Value`] に組み立てずに書いた、結果の JSON。
pub struct Answer(pub String);

impl Answer {
    /// # Errors
    ///
    /// [`MAX_ANSWER`] を超えるとき。
    pub fn new(result: impl Serialize, locale: Locale) -> Result<Self, ResponseError> {
        let mut written = Limited(Vec::new());
        // ほかに失敗するのは、文字列にならない名前の対応があるときだけで、答えにはない。
        serde_json::to_writer(&mut written, &result).map_err(|_| {
            let message = localized!(
                locale,
                "The answer is too large to send",
                "答えが大きすぎるので、送らない"
            );
            error(ErrorCode::RequestFailed, &message)
        })?;
        let written = String::from_utf8(written.0).expect("JSON is written in UTF-8");
        Ok(Self(written))
    }
}

/// [`MAX_ANSWER`] まで書けるもの。
struct Limited(Vec<u8>);

impl io::Write for Limited {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.0.len() + bytes.len() > MAX_ANSWER {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// 配列の答え。書くときに 1 つずつ作り、すべてを並べて持たない。
pub struct Each<I>(pub I);

impl<I: Iterator<Item: Serialize> + Clone> Serialize for Each<I> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.clone())
    }
}

impl Query {
    pub fn lane(&self) -> Lane {
        match self.kind {
            Kind::Actions(_) | Kind::Diagnostics => Lane::Lint,
            Kind::Completion(_) | Kind::Format(_) | Kind::Hover(_) | Kind::ResolveCompletion(_) => {
                Lane::External
            }
            Kind::References(..) | Kind::Rename(..) | Kind::Search(_) => Lane::Wide,
            Kind::Definition(_) | Kind::Highlight(_) | Kind::Outline | Kind::PrepareRename(_) => {
                Lane::Quick
            }
        }
    }

    /// 文書の内容が変わっても、いまの内容で答え直せるか。位置を尋ねるものは、前の内容の位置なので、できない。
    pub fn survives_edits(&self) -> bool {
        match self.kind {
            Kind::Diagnostics | Kind::Outline | Kind::ResolveCompletion(_) | Kind::Search(_) => {
                true
            }
            Kind::Actions(_)
            | Kind::Completion(_)
            | Kind::Definition(_)
            | Kind::Format(_)
            | Kind::Highlight(_)
            | Kind::Hover(_)
            | Kind::PrepareRename(_)
            | Kind::References(..)
            | Kind::Rename(..) => false,
        }
    }

    /// 作りかけの答えが、`change` で使えなくなるか。
    pub fn is_affected(&self, change: Change) -> bool {
        match (&self.kind, change) {
            (Kind::ResolveCompletion(_), _) => false,
            // ほかの文書の編集で、ShellCheck や shfmt を動かし直さない。どちらもディスクのファイルを読む。
            (
                Kind::Actions(_) | Kind::Diagnostics | Kind::Format(_) | Kind::Outline,
                Change::Document(path),
            ) => path == self.path,
            (Kind::Format(_) | Kind::Outline, Change::Files) => false,
            _ => true,
        }
    }

    /// 答えを作る。`cancelled` が立ったら、途中でやめる（答えは捨てられる）。
    pub fn answer(
        &self,
        snapshot: &Snapshot,
        client: Client,
        cancelled: &AtomicBool,
    ) -> Result<Answer, ResponseError> {
        let locale = client.locale;
        // 順を待つ間に、要らなくなったもの。
        if cancelled.load(Ordering::Relaxed) {
            return Answer::new(Value::Null, locale);
        }
        let path = &self.path;
        let pointed = |position: &Position, answer: &dyn Fn(&Pointed) -> _| match Pointed::new(
            snapshot, path, *position, client,
        ) {
            Some(pointed) => answer(&pointed),
            None => Answer::new(Value::Null, locale),
        };
        match &self.kind {
            Kind::Actions(asked) => actions::answer(snapshot, path, client, asked, cancelled),
            Kind::Completion(position) => {
                pointed(position, &|pointed| completion::answer(pointed, cancelled))
            }
            Kind::Definition(position) => pointed(position, &definition::answer),
            Kind::Diagnostics => diagnostics::answer(snapshot, path, client, cancelled),
            Kind::Format(options) => formatting::answer(snapshot, path, options, client, cancelled),
            Kind::Highlight(position) => pointed(position, &references::highlights),
            Kind::Hover(position) => {
                pointed(position, &|pointed| hover::answer(pointed, cancelled))
            }
            Kind::Outline => symbols::document(snapshot, path, client),
            Kind::PrepareRename(position) => pointed(position, &rename::prepare),
            Kind::References(position, include_declaration) => pointed(position, &|pointed| {
                references::list(pointed, *include_declaration, cancelled)
            }),
            Kind::Rename(position, new) => {
                pointed(position, &|pointed| rename::rename(pointed, new, cancelled))
            }
            Kind::ResolveCompletion(item) => completion::resolve(snapshot, item, client, cancelled),
            Kind::Search(query) => symbols::search(snapshot, query, client, cancelled),
        }
    }
}
