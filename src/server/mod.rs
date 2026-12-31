//! 標準入出力で話す言語サーバー。
//!
//! 状態を変えるのはメインループだけで、入力と裏の仕事の結果を 1 本の列（[`Event`]）で受け取る。
//! 要求には、その時点の写し（[`Snapshot`]）を渡し、専用のスレッドで答えを作る。

mod actions;
mod capabilities;
mod completion;
mod definition;
mod diagnostics;
mod folders;
mod formatting;
mod hover;
mod places;
mod pointed;
mod position;
mod query;
mod references;
mod rename;
mod symbols;
mod uri;

use std::collections::{BTreeMap, HashSet};
use std::io::{self, BufRead, BufReader};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use lsp_server::{ErrorCode, Message, Notification, Request, RequestId, Response, ResponseError};
use lsp_types::notification::{
    Cancel, DidChangeConfiguration, DidChangeTextDocument, DidChangeWatchedFiles,
    DidChangeWorkspaceFolders, DidCloseTextDocument, DidOpenTextDocument, DidSaveTextDocument,
    Exit, Initialized, Notification as _, Progress,
};
use lsp_types::request::{
    Initialize, RegisterCapability, Request as _, Shutdown, UnregisterCapability,
    WorkDoneProgressCreate, WorkspaceConfiguration, WorkspaceDiagnosticRefresh,
};
use lsp_types::{
    DidChangeWatchedFilesRegistrationOptions, FileSystemWatcher, GlobPattern, NumberOrString,
    ProgressParams, ProgressParamsValue, Registration, RegistrationParams, Unregistration,
    UnregistrationParams, Uri, VersionedTextDocumentIdentifier, WatchKind, WorkDoneProgress,
    WorkDoneProgressBegin, WorkDoneProgressCreateParams, WorkDoneProgressEnd,
};
use rayon::{ThreadPool, ThreadPoolBuilder};
use serde_json::{Value, json};
use taso_lsp_base::text::Text;
use taso_lsp_base::transport::{self, Incoming, Marked, Outgoing};

use crate::index::{Index, Summary};
use crate::locale::{Locale, localized};
use crate::log::{self, log};
use crate::project::{self, Reloaded};
use crate::settings::{SECTION, Settings};
use crate::syntax::Tree;
use query::{Answer, Asked, Change, Client, Document, Lane, Query, Snapshot, error};

/// 構文木をたどる所は再帰しないので、これで足りる。
const STACK: usize = 4 << 20;

/// 構文木と索引だけで答えるスレッドの数。ホバーと定義を同時に尋ねられても待たせない。
const RESPONDERS: usize = 2;

/// 外部のコマンドを待つスレッドの数。
const HELPERS: usize = 4;

/// 同時に動かす ShellCheck の数。
const LINTERS: usize = 2;

/// 見張るシェルのファイル。
const SCRIPTS: &str = "**/*.{sh,bash,inc,command,bats,zsh,ksh}";

/// 索引作りの進み具合の印。知らせる前の要求の番号にも使う。
const INDEXING: &str = "bash-taso-lsp/indexing";

/// ファイルの変更を知らせてもらう登録の印。登録の要求の番号にも使う。
const WATCHING: &str = "bash-taso-lsp/watching";

/// 設定の glob に当たるファイルの登録の印。
const WATCHING_WANTED: &str = "bash-taso-lsp/watching-wanted";

/// 相手の設定の変更を知らせてもらう登録の印。登録の要求の番号にも使う。
const CONFIGURING: &str = "bash-taso-lsp/configuring";

/// 診断を尋ね直すように頼む要求の番号。
const REFRESHING: &str = "bash-taso-lsp/refreshing";

/// 相手の設定の答えを待って、要求に答え始めない時間の上限。普通は、すぐに届く。
const SETTINGS_WAIT: Duration = Duration::from_secs(2);

/// 終わる前に、外部のコマンドが止まるのを待つ時間の上限。止め方の猶予（`process`）より長くする。
const STOP_WAIT: Duration = Duration::from_secs(1);

/// メインループが受け取るもの。
enum Event {
    Message(Incoming),
    /// 標準入力が閉じた。
    Disconnected,
    Indexed(Box<Index>),
    Reloaded(Reloaded),
    Answered {
        ticket: u64,
        answer: Result<Answer, ResponseError>,
    },
}

/// 標準入出力で、終わるまで話す。
///
/// # Errors
///
/// スレッドを作れないとき。
pub fn run() -> io::Result<ExitCode> {
    let (events, incoming) = channel();
    let (outgoing, messages) = channel::<Outgoing>();
    let input = events.clone();
    thread::Builder::new()
        .name("reader".into())
        .spawn(move || read(&mut BufReader::new(io::stdin()), &input))?;
    let writer = thread::Builder::new()
        .name("writer".into())
        .spawn(move || {
            let mut output = io::stdout().lock();
            messages
                .into_iter()
                .try_for_each(|message| message.write(&mut output))
        })?;
    let main = thread::Builder::new()
        .name("main loop".into())
        .stack_size(STACK)
        .spawn(move || serve(events, &incoming, outgoing))?;
    let code = main
        .join()
        .map_err(|_| io::Error::other("the main loop panicked"))??;
    // 残りの応答を書き終えてから終わる。相手が先に閉じていれば、書けなくてよい。
    writer.join().ok();
    Ok(code)
}

/// 入力が閉じるまで読み、最後に必ず [`Event::Disconnected`] を送る。
fn read(input: &mut impl BufRead, events: &Sender<Event>) {
    // 途中で落ちても知らせないと、メインループが、もう来ない入力を待ち続ける。落ちた場所は標準エラーに出る。
    catch_unwind(AssertUnwindSafe(|| read_messages(input, events))).ok();
    events.send(Event::Disconnected).ok();
}

fn read_messages(input: &mut impl BufRead, events: &Sender<Event>) {
    loop {
        match transport::read(input) {
            Ok(Some(incoming)) => {
                if events.send(Event::Message(incoming)).is_err() {
                    return;
                }
            }
            // 壊れたメッセージは飛ばす。番号も読めないので、応えようがない。
            Err(error) if error.kind() == io::ErrorKind::InvalidData => {
                log!(Warning, "skipped an unreadable message: {error}");
            }
            Ok(None) | Err(_) => return,
        }
    }
}

fn serve(
    events: Sender<Event>,
    incoming: &Receiver<Event>,
    outgoing: Sender<Outgoing>,
) -> io::Result<ExitCode> {
    let Some((id, params)) = await_initialize(incoming, &outgoing) else {
        return Ok(ExitCode::FAILURE);
    };
    let mut server = Server::new(&params, events, outgoing)?;
    let result = capabilities::initialize_result(server.client, server.has_folders);
    server.respond(id, Ok(result.to_string()));
    // 補完で待たせないよう、先に集めておく。
    let tools = server.snapshot.tools.clone();
    server.helpers.spawn(move || {
        tools.executables.names();
    });
    // 設定を尋ねられるなら、答えが届いてから読む。
    if !server.has_settings {
        server.start_indexing();
    }
    loop {
        let event = match server.settings_deadline {
            Some(deadline) => {
                incoming.recv_timeout(deadline.saturating_duration_since(Instant::now()))
            }
            None => incoming.recv().map_err(RecvTimeoutError::from),
        };
        match event {
            Ok(event) => {
                if let Some(code) = server.handle(event) {
                    server.stop(incoming);
                    return Ok(code);
                }
            }
            Err(RecvTimeoutError::Timeout) => server.stop_waiting_for_settings(),
            Err(RecvTimeoutError::Disconnected) => return Ok(ExitCode::FAILURE),
        }
    }
}

/// `initialize` を待つ。その前に終わったら `None`。
///
/// パラメーターは、届いたままの形で返す。`lsp-types` は 3.17 までで、3.18 の値を断ってしまう。使わない
/// 項目のために話を始められなくならないよう、要るものだけを読む。
fn await_initialize(
    incoming: &Receiver<Event>,
    outgoing: &Sender<Outgoing>,
) -> Option<(RequestId, Value)> {
    for event in incoming {
        let message = match event {
            Event::Message(incoming) => incoming.message,
            Event::Disconnected => break,
            _ => continue,
        };
        let (id, code, message) = match message {
            Message::Request(request) if request.method == Initialize::METHOD => {
                if request.params["capabilities"].is_object() {
                    return Some((request.id, request.params));
                }
                let message = localized!(
                    query::locale(&request.params),
                    "`capabilities` is missing",
                    "capabilities がない"
                );
                (request.id, ErrorCode::InvalidParams, message)
            }
            Message::Request(request) => (
                request.id,
                ErrorCode::ServerNotInitialized,
                // 相手の言語は、まだ分からない。
                "The server is not initialized".into(),
            ),
            Message::Notification(sent) if sent.method == Exit::METHOD => break,
            _ => continue,
        };
        let response = Response::new_err(id, code as i32, message);
        outgoing.send(Outgoing::Message(response.into())).ok();
    }
    None
}

/// まだ応えていない要求。
struct Pending {
    id: RequestId,
    query: Query,
    /// 届いた時点で知らされていた、ファイルの変更の回。
    needs: u64,
    state: State,
    cancelled: Arc<AtomicBool>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Waiting,
    /// 答えを作っている。
    Running,
    /// 作っている間に、もとになるものが変わった。終わったら作り直す。
    Outdated,
}

/// 裏で読んでいるもの。
struct Reading {
    /// 読み終えると、ここまでの変更が索引に入る。
    round: u64,
    /// [`Server::affects_answers`] を引き継いだもの。
    affects_answers: bool,
    cancelled: Arc<AtomicBool>,
}

/// 答えを尋ね直すように頼むこと。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Refreshing {
    /// 相手が受け付けない。
    Off,
    Idle,
    /// 相手の答えを待っている。
    Asked,
    /// 待つ間に、また索引が変わった。答えが届いたら、もう 1 度頼む。
    Outdated,
}

/// 索引作りの進み具合を、相手に見せてよいか。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reporting {
    /// 知らせないか、もう終わった。
    Off,
    /// 相手の了承を待っている。
    Asked,
    Begun,
}

struct Server {
    client: Client,
    events: Sender<Event>,
    outgoing: Sender<Outgoing>,
    responders: ThreadPool,
    /// 参照の検索など。長くかかっても、ほかの応答と、ファイルの読み直しを待たせない。
    searchers: ThreadPool,
    helpers: ThreadPool,
    linters: ThreadPool,
    background: ThreadPool,

    snapshot: Snapshot,

    /// 相手の用意ができて（`initialized`）、要求を送ってよい。
    is_ready: bool,
    /// 設定が揃い、初めの索引作りを始めた。
    starts_reading: bool,
    /// 作業フォルダーのすべてを、1 度は読んだ。
    is_indexed: bool,

    /// 届いた順。待っていたものも、この順に答えを作り始める。
    requests: BTreeMap<u64, Pending>,
    next_ticket: u64,

    /// ディスクから読む回。
    received: u64,
    applied: u64,
    /// 1 度に 1 つずつ読み、古い内容で上書きしない。
    reading: Option<Reading>,
    /// 次の回で読み直すパス。
    changed: HashSet<PathBuf>,
    /// `changed` に、索引が同じでも、ほかの文書の診断などを変えうるものがある。
    affects_answers: bool,
    /// 次の回で、すべてを読み直す。
    is_stale: bool,

    /// 知らせてほしいファイルの登録を、相手が受け付けるか。
    registers_watchers: bool,
    /// [`SCRIPTS`] のほかに、変更を知らせてもらっている glob。
    watched: Option<String>,
    /// 相手の設定を尋ねられるか。
    has_settings: bool,
    /// 設定が変わったら知らせてほしいことの登録を、相手が受け付けるか。
    registers_settings: bool,
    /// 設定を尋ねた回数。後から尋ねたものの答えだけを使う。
    settings_times: u32,
    /// 最後に尋ねた設定の答えを、いつまで待つか。待つ間は、要求に答え始めない。
    settings_deadline: Option<Instant>,
    /// 作業フォルダーを、相手が扱うか。
    has_folders: bool,
    shows_progress: bool,
    reporting: Reporting,
    refreshing: Refreshing,
    shut_down: bool,
}

impl Server {
    fn new(params: &Value, events: Sender<Event>, outgoing: Sender<Outgoing>) -> io::Result<Self> {
        log::set_from_environment();
        let capabilities = &params["capabilities"];
        let workspace = &capabilities["workspace"];
        let base = base_settings(&params["initializationOptions"]);
        let mut server = Self {
            client: Client::new(params),
            events,
            outgoing,
            responders: pool("responder", RESPONDERS)?,
            // 0 は、CPU の数だけ。
            searchers: pool("searcher", 0)?,
            helpers: pool("helper", HELPERS)?,
            linters: pool("linter", LINTERS)?,
            background: pool("background", 0)?,
            snapshot: Snapshot {
                folders: folders::initial(params),
                ..Snapshot::default()
            },
            is_ready: false,
            starts_reading: false,
            is_indexed: false,
            requests: BTreeMap::new(),
            next_ticket: 0,
            received: 0,
            applied: 0,
            reading: None,
            changed: HashSet::new(),
            affects_answers: false,
            is_stale: false,
            registers_watchers: workspace["didChangeWatchedFiles"]["dynamicRegistration"] == true,
            watched: None,
            has_settings: workspace["configuration"] == true,
            registers_settings: workspace["didChangeConfiguration"]["dynamicRegistration"] == true,
            settings_times: 0,
            settings_deadline: None,
            has_folders: workspace["workspaceFolders"] == true,
            shows_progress: capabilities["window"]["workDoneProgress"] == true,
            reporting: Reporting::Off,
            refreshing: if workspace["diagnostics"]["refreshSupport"] == true {
                Refreshing::Idle
            } else {
                Refreshing::Off
            },
            shut_down: false,
        };
        server.use_settings(base);
        Ok(server)
    }

    /// 起きたことを 1 つ扱う。終わるときは、終了コードを返す。
    fn handle(&mut self, event: Event) -> Option<ExitCode> {
        match event {
            Event::Message(Incoming { message, marked }) => match message {
                Message::Request(request) => self.request(request),
                Message::Notification(sent) if sent.method == Exit::METHOD => {
                    return Some(self.exit_code());
                }
                Message::Notification(sent) => self.notified(sent, &marked),
                Message::Response(response) => self.answered_by_client(&response),
            },
            Event::Disconnected => return Some(self.exit_code()),
            Event::Indexed(index) => self.indexed(*index),
            Event::Reloaded(reloaded) => self.reloaded(reloaded),
            Event::Answered { ticket, answer } => self.answered(ticket, answer),
        }
        None
    }

    /// 作りかけの答えをやめさせ、動いている外部のコマンドが止まるのを待つ。待つ時間には上限がある。
    fn stop(&self, incoming: &Receiver<Event>) {
        let deadline = Instant::now() + STOP_WAIT;
        let mut running = HashSet::new();
        for (ticket, request) in &self.requests {
            if request.state != State::Waiting {
                request.cancelled.store(true, Ordering::Relaxed);
                running.insert(*ticket);
            }
        }
        while !running.is_empty() {
            let left = deadline.saturating_duration_since(Instant::now());
            match incoming.recv_timeout(left) {
                Ok(Event::Answered { ticket, .. }) => {
                    running.remove(&ticket);
                }
                Ok(_) => {}
                Err(_) => return,
            }
        }
    }

    fn exit_code(&self) -> ExitCode {
        if self.shut_down {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        }
    }

    fn send(&self, message: impl Into<Message>) {
        // 相手が閉じていれば、まもなく `Disconnected` が届く。
        self.outgoing.send(Outgoing::Message(message.into())).ok();
    }

    /// `answer` は、結果を JSON にしたもの。
    fn respond(&self, id: RequestId, answer: Result<String, ResponseError>) {
        match answer {
            Ok(result) => {
                self.outgoing.send(Outgoing::Answer { id, result }).ok();
            }
            Err(error) => self.send(Response {
                id,
                response_result: Err(error),
            }),
        }
    }

    // 要求。

    fn request(&mut self, request: Request) {
        let id = request.id;
        if self.shut_down {
            let message = localized!(
                self.client.locale,
                "The server is shutting down",
                "shutdown の後の要求"
            );
            let error = error(ErrorCode::InvalidRequest, &message);
            return self.respond(id, Err(error));
        }
        let method = request.method.as_str();
        let asked = match method {
            Initialize::METHOD => {
                let message = localized!(
                    self.client.locale,
                    "`initialize` can be sent only once",
                    "initialize は 1 度だけ送れる"
                );
                Err(error(ErrorCode::InvalidRequest, &message))
            }
            Shutdown::METHOD => {
                self.shut_down = true;
                Ok(Asked::Known(Value::Null))
            }
            _ => query::read(method, request.params).unwrap_or_else(|| {
                let message = localized!(
                    self.client.locale,
                    "Unsupported request: {method}",
                    "扱わない要求: {method}"
                );
                Err(error(ErrorCode::MethodNotFound, &message))
            }),
        };
        match asked {
            Ok(Asked::Query(query)) => self.start(id, query),
            Ok(Asked::Known(value)) => self.respond(id, Ok(value.to_string())),
            Err(error) => self.respond(id, Err(error)),
        }
    }

    fn start(&mut self, id: RequestId, query: Query) {
        let ticket = self.next_ticket;
        self.next_ticket += 1;
        self.requests.insert(
            ticket,
            Pending {
                id,
                query,
                needs: self.received,
                state: State::Waiting,
                cancelled: Arc::default(),
            },
        );
        self.start_ready();
    }

    /// 待っていた変更が索引に入った要求の、答えを作り始める。
    fn start_ready(&mut self) {
        if self.settings_deadline.is_some() {
            return;
        }
        for (ticket, request) in &mut self.requests {
            if request.state != State::Waiting || request.needs > self.applied {
                continue;
            }
            request.state = State::Running;
            let ticket = *ticket;
            let query = request.query.clone();
            let cancelled = request.cancelled.clone();
            let snapshot = self.snapshot.clone();
            let client = self.client;
            let events = self.events.clone();
            let pool = match query.lane() {
                Lane::Quick => &self.responders,
                Lane::Wide => &self.searchers,
                Lane::External => &self.helpers,
                Lane::Lint => &self.linters,
            };
            pool.spawn(move || {
                let answer = guarded(client.locale, || {
                    query.answer(&snapshot, client, &cancelled)
                });
                // 写しを先に手放し、メインループが索引を複製せずに書き換えられるようにする。
                drop(snapshot);
                // 取り消された要求なら、メインループが捨てる。
                let answer = answer.flatten();
                events.send(Event::Answered { ticket, answer }).ok();
            });
        }
    }

    fn answered(&mut self, ticket: u64, answer: Result<Answer, ResponseError>) {
        // 取り消したか、内容が変わったもの。応え終えている。
        let Some(request) = self.requests.get_mut(&ticket) else {
            return;
        };
        if request.state == State::Outdated {
            // 尋ねられた位置は変わらないので、作り直す。
            request.state = State::Waiting;
            request.cancelled = Arc::default();
            return self.start_ready();
        }
        if let Some(request) = self.requests.remove(&ticket) {
            self.respond(request.id, answer.map(|Answer(result)| result));
        }
    }

    /// `snapshot` が変わった。使えなくなった作りかけの答えをやめさせる（[`Self::answered`] で作り直す）。
    fn snapshot_changed(&mut self, change: Change) {
        for request in self.requests.values_mut() {
            if request.state == State::Running && request.query.is_affected(change) {
                request.state = State::Outdated;
                request.cancelled.store(true, Ordering::Relaxed);
            }
        }
    }

    /// `matches` に当たる要求をやめ、`code` で応える。
    fn abandon(&mut self, code: ErrorCode, message: &str, matches: impl Fn(&Pending) -> bool) {
        let abandoned: Vec<Pending> = self
            .requests
            .extract_if(.., |_, request| matches(request))
            .map(|(_, request)| request)
            .collect();
        for request in abandoned {
            request.cancelled.store(true, Ordering::Relaxed);
            self.respond(request.id, Err(error(code, message)));
        }
    }

    // 知らせ。

    fn notified(&mut self, sent: Notification, marked: &Marked) {
        let method = sent.method.clone();
        if let Err(error) = self.notification(sent, marked) {
            log!(Warning, "cannot read {method}: {error}");
        }
    }

    /// `marked` は、`sent` と一緒に読んだもの。
    fn notification(&mut self, sent: Notification, marked: &Marked) -> serde_json::Result<()> {
        fn params<N: lsp_types::notification::Notification>(
            sent: Notification,
        ) -> serde_json::Result<N::Params> {
            serde_json::from_value(sent.params)
        }

        match sent.method.as_str() {
            Initialized::METHOD => {
                self.is_ready = true;
                self.ask_settings();
                self.ask_to_tell_settings();
                self.ask_to_watch();
                self.watch_wanted();
                self.ask_to_report();
            }
            Cancel::METHOD => {
                let id = match params::<Cancel>(sent)?.id {
                    NumberOrString::Number(id) => id.into(),
                    NumberOrString::String(id) => id.into(),
                };
                let message = localized!(self.client.locale, "Cancelled", "取り消された");
                self.abandon(ErrorCode::RequestCanceled, &message, |request| {
                    request.id == id
                });
            }
            DidOpenTextDocument::METHOD => {
                let document = params::<DidOpenTextDocument>(sent)?.text_document;
                let open = |_: Option<&Text>| Some(Text::open(document.text, marked));
                self.edit(&document.uri, document.version, None, open);
            }
            DidChangeTextDocument::METHOD => {
                let params = params::<DidChangeTextDocument>(sent)?;
                let encoding = self.client.encoding;
                let VersionedTextDocumentIdentifier { uri, version } = &params.text_document;
                self.edit(uri, *version, Some(Instant::now()), |before| {
                    let mut text = before?.clone();
                    encoding.apply(&mut text, &params.content_changes, marked);
                    Some(text)
                });
            }
            DidSaveTextDocument::METHOD => {
                let uri = params::<DidSaveTextDocument>(sent)?.text_document.uri;
                self.disk_changed(uri::to_path(&uri).into_iter().collect());
            }
            DidCloseTextDocument::METHOD => {
                let uri = params::<DidCloseTextDocument>(sent)?.text_document.uri;
                if let Some(path) = uri::name(&uri)
                    && Arc::make_mut(&mut self.snapshot.documents)
                        .remove(&path)
                        .is_some()
                {
                    self.content_changed(&path);
                    self.reload([path]);
                }
            }
            DidChangeWatchedFiles::METHOD => {
                let changes = params::<DidChangeWatchedFiles>(sent)?.changes;
                let paths = changes.iter();
                let paths = paths.filter_map(|change| uri::to_path(&change.uri));
                self.disk_changed(paths.collect());
            }
            DidChangeConfiguration::METHOD => {
                if self.has_settings {
                    // 届いた値は使わず、尋ね直す。何を書いて知らせるかは、相手によって違う。
                    self.ask_settings();
                } else {
                    self.change_settings(&sent.params["settings"][SECTION]);
                }
            }
            DidChangeWorkspaceFolders::METHOD => {
                let event = params::<DidChangeWorkspaceFolders>(sent)?.event;
                self.change_folders(
                    &folders::paths(&event.removed),
                    &folders::paths(&event.added),
                );
            }
            _ => {}
        }
        Ok(())
    }

    /// 開いている文書の内容を、`edit` の返すものにする。
    fn edit(
        &mut self,
        uri: &Uri,
        version: i32,
        edited: Option<Instant>,
        edit: impl FnOnce(Option<&Text>) -> Option<Text>,
    ) {
        let Some(path) = uri::name(uri) else {
            return;
        };
        let before = self.snapshot.documents.get(&path);
        let Some(text) = edit(before.map(|document| &document.text)) else {
            return;
        };
        // 文字列でなく [`Text`] で比べる。片側だけの文字の値は、文字列には表れない。
        let same = before.filter(|document| document.text == text);
        let (tree, edited) = match same {
            Some(document) => (document.tree.clone(), document.edited),
            None => match guarded(self.client.locale, || Tree::parse(text.as_str())) {
                Ok(tree) => (Arc::new(tree), edited),
                Err(_) => return,
            },
        };
        let is_changed = same.is_none();
        let document = Document {
            uri: uri.clone(),
            version,
            text,
            tree,
            edited,
        };
        Arc::make_mut(&mut self.snapshot.documents).insert(path.clone(), Arc::new(document));
        if is_changed {
            self.content_changed(&path);
            self.summarize(&path);
            self.load_sourced();
        }
    }

    /// 開いている文書 `path` を、索引に入れる。
    fn summarize(&mut self, path: &Path) {
        let Some(document) = self.snapshot.documents.get(path) else {
            return;
        };
        let before = self.snapshot.index.file(path);
        let summary = Summary::new(&document.tree, path);
        let before = before.map(|before| &**before);
        let summary = summary.resolved(path, &self.snapshot.folders, before);
        if before != Some(&summary) {
            let index = Arc::make_mut(&mut self.snapshot.index);
            index.set(path.into(), Some(Arc::new(summary)));
        }
    }

    /// `source` の行き先で、まだ知らないファイルを読む。あったかを返す。
    fn load_sourced(&mut self) -> bool {
        let missing = self.snapshot.index.missing();
        if !missing.is_empty() {
            self.reload(missing.iter().map(|path| path.to_path_buf()));
        }
        !missing.is_empty()
    }

    /// 開いているファイルの内容が変わった。前の内容の位置を尋ねた要求には、もう答えられない。
    ///
    /// 位置を尋ねない要求（[`Query::survives_edits`]）は、いまの内容で作り直す。
    fn content_changed(&mut self, path: &Path) {
        self.snapshot_changed(Change::Document(path));
        let message = localized!(self.client.locale, "Content modified", "内容が変わった");
        self.abandon(ErrorCode::ContentModified, &message, |request| {
            request.query.path == path && !request.query.survives_edits()
        });
    }

    // ディスクの内容。

    /// ディスクの `paths` が変わった。
    fn disk_changed(&mut self, paths: Vec<PathBuf>) {
        if paths.iter().any(|path| self.may_be_read(path)) {
            self.snapshot.tools.disk_changed();
            self.affects_answers = true;
        }
        self.reload(paths);
    }

    /// `path` の中身が、ほかの文書の診断に使われうるか。開いている文書そのものの診断は、ディスクを見ない。
    ///
    /// ほかの文書の ShellCheck は、ディスクのファイルを読む。索引が行き先を知らない `source` もたどるので、
    /// 開いている文書に名前が書かれていれば、使われうるとみなす。
    fn may_be_read(&self, path: &Path) -> bool {
        let documents = &self.snapshot.documents;
        let Some(name) = path.file_stem().and_then(|name| name.to_str()) else {
            return true;
        };
        // 索引ができるまでは、つながりが分からない。
        if !self.is_indexed || !documents.contains_key(path) || name.ends_with("shellcheckrc") {
            return true;
        }
        let mut others = documents.iter().filter(|(other, _)| *other != path);
        others.any(|(_, document)| document.text.as_str().contains(name))
            || !self.snapshot.index.linked(path, false).is_empty()
    }

    /// 作業フォルダーのすべてを読み直す。
    fn start_indexing(&mut self) {
        self.starts_reading = true;
        self.watch_wanted();
        self.is_stale = true;
        self.received += 1;
        // 読んでいるものは、もう要らない。
        if let Some(reading) = &self.reading {
            reading.cancelled.store(true, Ordering::Relaxed);
        }
        self.start_reading();
    }

    fn indexed(&mut self, index: Index) {
        self.is_indexed |= !self.is_stale;
        self.snapshot.index = Arc::new(index);
        let documents: Vec<PathBuf> = self.snapshot.documents.keys().cloned().collect();
        for path in documents {
            // 前の行き先は、使い回さない。
            Arc::make_mut(&mut self.snapshot.index).set((*path).into(), None);
            self.summarize(&path);
        }
        if self.reporting == Reporting::Begun && !self.is_stale {
            self.end_report();
        }
        self.finish_reading(true);
        self.refresh();
    }

    /// 開いた文書の編集のほかで診断が変わりうるので、尋ね直すように頼む。
    ///
    /// 相手が答えるまでに続けて変わったら、答えの後に 1 度だけ頼む。
    fn refresh(&mut self) {
        match self.refreshing {
            Refreshing::Idle if !self.shut_down => {
                self.refreshing = Refreshing::Asked;
                self.send(Request::new(
                    REFRESHING.to_owned().into(),
                    WorkspaceDiagnosticRefresh::METHOD.into(),
                    (),
                ));
            }
            Refreshing::Asked => self.refreshing = Refreshing::Outdated,
            Refreshing::Off | Refreshing::Idle | Refreshing::Outdated => {}
        }
    }

    /// 索引に関わるファイルの変更を、知らせるように頼む。断られても、開いた文書の変更は分かる。
    fn ask_to_watch(&self) {
        if !self.registers_watchers {
            return;
        }
        let watcher = |glob: &str, kind| FileSystemWatcher {
            glob_pattern: GlobPattern::String(glob.into()),
            kind,
        };
        let options = DidChangeWatchedFilesRegistrationOptions {
            watchers: vec![
                watcher(SCRIPTS, None),
                // ShellCheck の設定。
                watcher("**/{.shellcheckrc,shellcheckrc}", None),
                // ディレクトリごと消えると、中のファイルは知らされないことがある。
                watcher("**", Some(WatchKind::Delete)),
            ],
        };
        self.register(
            WATCHING.into(),
            DidChangeWatchedFiles::METHOD,
            json!(options),
        );
    }

    /// 設定の glob に当たるファイルの変更も、知らせるように頼む。
    ///
    /// LSP の glob で書けないもの（既定の `@(…)` など）は頼めない。既定のものは [`SCRIPTS`] に含まれる。
    fn watch_wanted(&mut self) {
        if !self.registers_watchers || !self.is_ready {
            return;
        }
        let wanted = &self.snapshot.settings.glob_pattern;
        let is_written = !wanted.is_empty() && !wanted.contains(['(', '\\']);
        let wanted = is_written.then(|| wanted.clone());
        if wanted == self.watched {
            return;
        }
        if self.watched.is_some() {
            self.send(Request::new(
                format!("{WATCHING_WANTED}/end").into(),
                UnregisterCapability::METHOD.into(),
                UnregistrationParams {
                    unregisterations: vec![Unregistration {
                        id: WATCHING_WANTED.into(),
                        method: DidChangeWatchedFiles::METHOD.into(),
                    }],
                },
            ));
        }
        if let Some(wanted) = &wanted {
            let options = json!({ "watchers": [{ "globPattern": wanted }] });
            let method = DidChangeWatchedFiles::METHOD;
            self.register(WATCHING_WANTED.into(), method, options);
        }
        self.watched = wanted;
    }

    /// 知らせ `method` を送るように頼む。
    fn register(&self, id: String, method: &str, options: Value) {
        self.send(Request::new(
            id.clone().into(),
            RegisterCapability::METHOD.into(),
            RegistrationParams {
                registrations: vec![Registration {
                    id,
                    method: method.into(),
                    register_options: Some(options),
                }],
            },
        ));
    }

    fn change_folders(&mut self, removed: &[PathBuf], added: &[PathBuf]) {
        let folders = self.snapshot.folders.changed(removed, added);
        if folders != self.snapshot.folders {
            self.snapshot.folders = folders;
            self.snapshot_changed(Change::Files);
            self.start_indexing();
        }
    }

    // 相手の設定。

    fn ask_settings(&mut self) {
        if !self.has_settings || self.shut_down {
            return;
        }
        self.settings_times += 1;
        // 続けて変わっても、待つ時間を延ばさない。
        self.settings_deadline
            .get_or_insert_with(|| Instant::now() + SETTINGS_WAIT);
        self.send(Request::new(
            settings_id(self.settings_times),
            WorkspaceConfiguration::METHOD.into(),
            json!({ "items": [{ "section": SECTION }] }),
        ));
    }

    /// 設定が変わったら、知らせるように頼む。
    fn ask_to_tell_settings(&self) {
        if self.has_settings && self.registers_settings {
            self.register(
                CONFIGURING.into(),
                DidChangeConfiguration::METHOD,
                json!({ "section": SECTION }),
            );
        }
    }

    /// 最後に尋ねた設定の答えが届いた。断られたら、前の設定のままにする。
    fn settings_answered(&mut self, response: &Response) {
        self.settings_deadline = None;
        match &response.response_result {
            Ok(result) => self.change_settings(&result[0]),
            Err(error) => log!(Warning, "cannot get the settings: {}", error.message),
        }
        self.index_first();
        self.start_ready();
    }

    /// 相手が設定を答えないので、いまの索引で答え始める。後から届けば、そのときに使う。
    fn stop_waiting_for_settings(&mut self) {
        log!(
            Warning,
            "the client has not answered `workspace/configuration` yet"
        );
        self.settings_deadline = None;
        self.index_first();
        self.start_ready();
    }

    /// 設定を待って始めていなかった、初めの索引作り。
    fn index_first(&mut self) {
        if self.starts_reading {
            return;
        }
        self.start_indexing();
        self.wait_for_reading();
    }

    /// 待たせていた要求にも、いま頼んである分を読み終えてから答える。
    fn wait_for_reading(&mut self) {
        for request in self.requests.values_mut() {
            if request.state == State::Waiting {
                request.needs = self.received;
            }
        }
    }

    /// 相手の設定 `written` を使う。設定がなければ（`null` など）、いまのまま。
    fn change_settings(&mut self, written: &Value) {
        if !written.is_object() {
            return;
        }
        // 本家と同じく、書かれていない項目は、環境変数でなく既定値にする。
        match Settings::default().with(written) {
            Ok(settings) => self.use_settings(settings),
            Err(cause) => log!(Warning, "ignored the settings: {cause}"),
        }
    }

    fn use_settings(&mut self, settings: Settings) {
        if *self.snapshot.settings == settings {
            return;
        }
        if let Some(level) = settings.log_level {
            log::set(level);
        }
        let collects_same = settings.collects_like(&self.snapshot.settings);
        self.snapshot.settings = Arc::new(settings);
        self.snapshot.tools.settings_changed();
        self.snapshot_changed(Change::Settings);
        // 初めの索引作りは、設定が揃ってから始める。
        if self.starts_reading {
            if !collects_same {
                self.start_indexing();
            }
            self.refresh();
        }
    }

    /// `paths` をディスクから読み直す。
    fn reload(&mut self, paths: impl IntoIterator<Item = PathBuf>) {
        let mut paths = paths.into_iter().peekable();
        if paths.peek().is_some() {
            self.changed.extend(paths);
            self.received += 1;
            self.start_reading();
        }
    }

    fn start_reading(&mut self) {
        if self.reading.is_some() || (self.changed.is_empty() && !self.is_stale) {
            return;
        }
        let cancelled = Arc::<AtomicBool>::default();
        self.reading = Some(Reading {
            round: self.received,
            affects_answers: std::mem::take(&mut self.affects_answers),
            cancelled: cancelled.clone(),
        });
        let changed = std::mem::take(&mut self.changed);
        let folders = self.snapshot.folders.clone();
        let settings = self.snapshot.settings.clone();
        let index = self.snapshot.index.clone();
        let events = self.events.clone();
        if std::mem::take(&mut self.is_stale) {
            self.background.spawn(move || {
                drop(index);
                let load = || project::load(&folders, &settings, &cancelled);
                let index = catch_unwind(AssertUnwindSafe(load)).unwrap_or_default();
                events.send(Event::Indexed(Box::new(index))).ok();
            });
            return;
        }
        self.background.spawn(move || {
            let reload = || project::reload(&index, &folders, &settings, &changed, &cancelled);
            let reloaded = catch_unwind(AssertUnwindSafe(reload));
            // 写しを先に手放し、メインループが索引を複製せずに書き換えられるようにする。
            drop(index);
            // 落ちても同じファイルを読み直し続けないよう、何もないファイルとする。
            let reloaded = reloaded.unwrap_or_else(|_| Reloaded::empty(&changed));
            events.send(Event::Reloaded(reloaded)).ok();
        });
    }

    fn reloaded(&mut self, reloaded: Reloaded) {
        let mut is_changed = self
            .reading
            .as_ref()
            .is_some_and(|reading| reading.affects_answers);
        for file in reloaded.files {
            // 開いている文書は、ディスクより優先する。行き先を確かめ直したものだけを受け取る。
            let after = match self.snapshot.documents.get(&*file.path) {
                Some(document) => {
                    let summary = Summary::new(&document.tree, &file.path);
                    let summary = summary.resolved(&file.path, &self.snapshot.folders, None);
                    Some(Arc::new(summary))
                }
                None => file.after,
            };
            is_changed |= Arc::make_mut(&mut self.snapshot.index).set(file.path, after);
        }
        self.finish_reading(is_changed);
        if is_changed {
            self.refresh();
        }
    }

    /// `is_changed` は、作りかけの答えを使えなくする変更があったか。
    fn finish_reading(&mut self, is_changed: bool) {
        if is_changed {
            self.snapshot_changed(Change::Files);
        }
        if let Some(read) = self.reading.take() {
            self.applied = read.round;
        }
        // 読む間に開いた文書の行き先。待たせていた要求にも、それを読み終えてから答える。
        if self.load_sourced() {
            self.wait_for_reading();
        }
        self.start_reading();
        self.start_ready();
    }

    // 索引作りの進み具合。

    fn ask_to_report(&mut self) {
        if !self.shows_progress {
            return;
        }
        self.reporting = Reporting::Asked;
        self.send(Request::new(
            INDEXING.to_owned().into(),
            WorkDoneProgressCreate::METHOD.into(),
            WorkDoneProgressCreateParams {
                token: NumberOrString::String(INDEXING.into()),
            },
        ));
    }

    fn answered_by_client(&mut self, response: &Response) {
        if response.id == REFRESHING.to_owned().into() {
            let before = self.refreshing;
            if matches!(before, Refreshing::Asked | Refreshing::Outdated) {
                self.refreshing = Refreshing::Idle;
            }
            if before == Refreshing::Outdated {
                self.refresh();
            }
            return;
        }
        if response.id == settings_id(self.settings_times) {
            return self.settings_answered(response);
        }
        if self.reporting != Reporting::Asked || response.id != INDEXING.to_owned().into() {
            return;
        }
        if response.response_result.is_err() {
            self.reporting = Reporting::Off;
            return;
        }
        self.reporting = Reporting::Begun;
        self.report(WorkDoneProgress::Begin(WorkDoneProgressBegin {
            title: localized!(
                self.client.locale,
                "Indexing workspace",
                "ワークスペースの索引を作成中"
            ),
            ..WorkDoneProgressBegin::default()
        }));
        // 了承より先に、索引ができていた。
        if self.is_indexed {
            self.end_report();
        }
    }

    fn end_report(&mut self) {
        self.report(WorkDoneProgress::End(WorkDoneProgressEnd::default()));
        self.reporting = Reporting::Off;
    }

    fn report(&self, progress: WorkDoneProgress) {
        self.send(Notification::new(
            Progress::METHOD.into(),
            ProgressParams {
                token: NumberOrString::String(INDEXING.into()),
                value: ProgressParamsValue::WorkDone(progress),
            },
        ));
    }
}

/// 環境変数と、`initializationOptions` の `options` の設定。読めないものは、使わずに記録に残す。
fn base_settings(options: &Value) -> Settings {
    let settings = Settings::of_process().unwrap_or_else(|cause| {
        log!(Warning, "ignored the environment variables: {cause}");
        Settings::default()
    });
    if !options.is_object() {
        return settings;
    }
    settings.with(options).unwrap_or_else(|cause| {
        log!(Warning, "ignored `initializationOptions`: {cause}");
        settings
    })
}

/// `times` 回目に設定を尋ねる要求の番号。
fn settings_id(times: u32) -> RequestId {
    format!("bash-taso-lsp/settings/{times}").into()
}

fn pool(name: &'static str, threads: usize) -> io::Result<ThreadPool> {
    ThreadPoolBuilder::new()
        .num_threads(threads)
        .thread_name(move |number| format!("{name} {number}"))
        .stack_size(STACK)
        .build()
        .map_err(io::Error::other)
}

/// `work` が落ちても、サーバーを続ける。落ちた場所は標準エラーに出る。
fn guarded<T>(locale: Locale, work: impl FnOnce() -> T) -> Result<T, ResponseError> {
    catch_unwind(AssertUnwindSafe(work)).map_err(|_| {
        let message = localized!(
            locale,
            "The server crashed while preparing the answer",
            "答えを作る途中で落ちた"
        );
        error(ErrorCode::InternalError, &message)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 読もうとすると落ちる入力。
    struct Panicking;

    impl io::Read for Panicking {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            panic!("わざと落とす");
        }
    }

    impl BufRead for Panicking {
        fn fill_buf(&mut self) -> io::Result<&[u8]> {
            panic!("わざと落とす");
        }

        fn consume(&mut self, _: usize) {}
    }

    #[test]
    fn a_panic_while_reading_disconnects() {
        let (events, incoming) = channel();
        read(&mut Panicking, &events);
        assert!(matches!(incoming.try_recv(), Ok(Event::Disconnected)));
        assert!(incoming.try_recv().is_err());
    }

    #[test]
    fn a_panic_becomes_an_error_and_the_thread_survives() {
        let (sender, results) = channel();
        let pool = pool("test", 1).unwrap();
        for panics in [true, false] {
            let sender = sender.clone();
            pool.spawn(move || {
                let result = guarded(Locale::default(), || {
                    assert!(!panics, "わざと落とす");
                    1
                });
                sender.send(result.map_err(|error| error.code)).unwrap();
            });
        }
        assert_eq!(
            results.recv().unwrap(),
            Err(ErrorCode::InternalError as i32)
        );
        assert_eq!(results.recv().unwrap(), Ok(1));
    }
}
