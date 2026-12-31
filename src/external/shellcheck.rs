// Ported from bash-language-server (MIT, Copyright (c) 2018 Mads Hartmann): server/src/shellcheck/index.ts, server/src/shellcheck/types.ts @ e80ae931e3c85188594d8c2600036d62d3dec245
//! ShellCheck の起動と、その結果の控え。
//!
//! 同じ文書を同時に 2 つ調べない。診断とコードアクションを続けて尋ねられても、動かすのは 1 度だけ。

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde::Deserialize;

use super::process::{self, Call, Failure};
use crate::dialect::Dialect;
use crate::folders::Folders;
use crate::log::log;
use crate::settings::Settings;
use crate::text::TextRange;

/// 編集が続く間は動かさないように、最後の編集から待つ時間。
const DEBOUNCE: Duration = Duration::from_millis(500);

const TIMEOUT: Duration = Duration::from_secs(10);

/// 待つ間に、取り消しを確かめる間隔。
const TICK: Duration = Duration::from_millis(10);

/// 結果を控える文書の数の上限。
const MAX_RESULTS: usize = 64;

/// ShellCheck の扱う方言。
const DIALECTS: [&str; 5] = ["sh", "bash", "dash", "ksh", "busybox"];

/// 調べる内容と、調べ方。同じなら、ディスクが変わらない限り、結果も同じ。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub program: OsString,
    pub arguments: Vec<OsString>,
    /// 動かすディレクトリ。標準入力から読む ShellCheck は、ここから上に `.shellcheckrc` を探す。
    pub directory: Option<PathBuf>,
    pub source: Arc<str>,
}

impl Request {
    /// `path` は文書の名前。ShellCheck を使わない設定か、扱わない方言なら `None`。
    #[must_use]
    pub fn new(
        path: &Path,
        source: &Arc<str>,
        settings: &Settings,
        folders: &Folders,
    ) -> Option<Self> {
        if settings.shellcheck_path.is_empty() {
            return None;
        }
        let mut arguments: Vec<OsString> = Vec::new();
        let dialect = Dialect::of(&path.to_string_lossy(), source);
        // 書かれていれば、扱わないシェルでも、ShellCheck に判定を任せる。
        if dialect.shebang.is_none() && dialect.directive.is_none() {
            let name = dialect.name.filter(|name| DIALECTS.contains(name))?;
            let is_shell =
                |argument: &String| argument.starts_with("--shell") || argument.starts_with("-s");
            // ShellCheck は、先に書いたものを使う。
            if !settings.shellcheck_arguments.iter().any(is_shell) {
                arguments.push(format!("--shell={name}").into());
            }
        }
        arguments.push("--format=json1".into());
        if settings.shellcheck_external_sources {
            arguments.push("--external-sources".into());
        }
        // `file:` でない文書には、ディスクの場所がない。
        let directory = path.is_absolute().then(|| path.parent()).flatten();
        let sources = folders.root_of(path).into_iter().chain(directory);
        for directory in sources {
            let mut argument = OsString::from("--source-path=");
            argument.push(directory);
            arguments.push(argument);
        }
        arguments.extend(settings.shellcheck_arguments.iter().map(Into::into));
        arguments.push("-".into());
        // 相対パスのコマンドは、サーバーのディレクトリから探す。まだ保存されていないディレクトリもありうる。
        let program = Path::new(&settings.shellcheck_path);
        let is_moved = program.is_absolute() || program.components().count() == 1;
        let directory = directory.filter(|directory| is_moved && directory.is_dir());
        Some(Self {
            program: program.into(),
            arguments,
            directory: directory.map(Into::into),
            source: source.clone(),
        })
    }
}

/// ShellCheck の見つけたこと。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub range: TextRange,
    pub level: Level,
    /// `SC` の後ろの番号。
    pub code: u32,
    pub message: String,
    /// 直し方。まとめて当てる。なければ空。
    pub fix: Vec<Replacement>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Warning,
    Info,
    Style,
    /// 知らないものも、見落とさないように、これとする。
    #[serde(other)]
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Replacement {
    pub range: TextRange,
    pub text: String,
    /// 大きいものから当てる。
    pub precedence: i64,
    /// 同じ位置に後から当てるものを、この後ろに置くか。
    pub is_before: bool,
}

/// `--format=json1` の出力。
#[derive(Deserialize)]
struct Written {
    comments: Vec<WrittenComment>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WrittenComment {
    file: String,
    level: Level,
    code: u32,
    message: String,
    fix: Option<WrittenFix>,
    #[serde(flatten)]
    place: WrittenPlace,
}

#[derive(Deserialize)]
struct WrittenFix {
    replacements: Vec<WrittenReplacement>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WrittenReplacement {
    precedence: i64,
    insertion_point: String,
    replacement: String,
    #[serde(flatten)]
    place: WrittenPlace,
}

/// 行も列も 1 から数える。列は文字（コードポイント）の数で、タブも 1 つ。
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
struct WrittenPlace {
    line: u32,
    end_line: u32,
    column: u32,
    end_column: u32,
}

impl WrittenPlace {
    fn ends(self) -> [(u32, u32); 2] {
        [(self.line, self.column), (self.end_line, self.end_column)]
    }
}

/// `source` を調べた出力を読む。
///
/// # Errors
///
/// `--format=json1` の形でないとき。
pub fn read(output: &[u8], source: &str) -> serde_json::Result<Vec<Finding>> {
    let Written { mut comments } = serde_json::from_slice(output)?;
    // `--check-sourced` を付けると、`source` したファイルのものも混ざる。
    comments.retain(|comment| comment.file == "-");
    let fixes = |comment: &WrittenComment| {
        let fix = comment.fix.iter().flat_map(|fix| &fix.replacements);
        fix.map(|replacement| replacement.place).collect::<Vec<_>>()
    };
    let places = comments.iter().flat_map(|comment| {
        let fixes = fixes(comment).into_iter();
        std::iter::once(comment.place).chain(fixes)
    });
    let offsets = Offsets::new(source, places.flat_map(WrittenPlace::ends).collect());
    let found = comments.into_iter().map(|comment| {
        let fix = comment.fix.into_iter().flat_map(|fix| fix.replacements);
        let fix = fix.map(|replacement| Replacement {
            range: offsets.range(replacement.place),
            text: replacement.replacement,
            precedence: replacement.precedence,
            is_before: replacement.insertion_point == "beforeStart",
        });
        Finding {
            range: offsets.range(comment.place),
            level: comment.level,
            code: comment.code,
            message: comment.message,
            fix: fix.collect(),
        }
    });
    Ok(found.collect())
}

/// 行と列の、バイトの位置。長い 1 行に多くあっても、ソースを 1 度だけ数える。
struct Offsets(Vec<((u32, u32), u32)>);

impl Offsets {
    fn new(source: &str, mut places: Vec<(u32, u32)>) -> Self {
        places.sort_unstable();
        places.dedup();
        let mut found = Vec::with_capacity(places.len());
        let mut left = places.into_iter().peekable();
        let mut start = 0;
        for (number, line) in (1..).zip(source.split_inclusive('\n')) {
            // 改行は、列に数えない。
            let text = line.strip_suffix('\n');
            let text = text.map_or(line, |text| text.strip_suffix('\r').unwrap_or(text));
            let mut letters = text.char_indices();
            let mut column = 1;
            let mut at = 0;
            while let Some(place) = left.next_if(|(line, _)| *line <= number) {
                while column < place.1 {
                    let Some((begin, letter)) = letters.next() else {
                        break;
                    };
                    column += 1;
                    at = begin + letter.len_utf8();
                }
                found.push((place, TextRange::at(start + at, 0).start));
            }
            if left.peek().is_none() {
                break;
            }
            start += line.len();
        }
        let end = TextRange::at(source.len(), 0).start;
        found.extend(left.map(|place| (place, end)));
        Self(found)
    }

    fn range(&self, place: WrittenPlace) -> TextRange {
        let [start, end] = place.ends().map(|place| {
            let at = self.0.binary_search_by_key(&place, |(place, _)| *place);
            at.map_or(0, |at| self.0[at].1)
        });
        TextRange::new(start, end.max(start))
    }
}

/// 文書ごとの結果の控え。
#[derive(Default)]
pub struct Shellcheck {
    state: Mutex<State>,
    /// 調べ終えたか、やめた。
    finished: Condvar,
}

#[derive(Default)]
struct State {
    /// 控えを捨てた回数。調べる間に変わったら、その結果は控えない。
    generation: u64,
    results: HashMap<PathBuf, (Request, Arc<[Finding]>)>,
    /// いま調べている文書。
    running: HashSet<PathBuf>,
    /// 見つからなかったコマンド。設定が変わるまで、もう起動しない。
    missing: Option<OsString>,
    /// もう記録した、使えない理由。
    reported: HashSet<&'static str>,
}

impl Shellcheck {
    /// 設定が変わった。見つからなかったコマンドも、もう一度探す。
    pub fn settings_changed(&self) {
        let mut state = self.state();
        state.missing = None;
        state.reported.clear();
        state.forget();
    }

    /// ディスクの中身が変わったかもしれない。`source` するファイルと `.shellcheckrc` を読み直す。
    pub fn disk_changed(&self) {
        self.state().forget();
    }

    /// 文書 `path` を調べる。`edited` は、最後に編集された時刻。
    ///
    /// ShellCheck を使えなければ空で、`cancelled` なら `None`。
    pub fn check(
        &self,
        path: &Path,
        request: &Request,
        edited: Option<Instant>,
        cancelled: &AtomicBool,
    ) -> Option<Arc<[Finding]>> {
        let begins = edited.map(|edited| edited + DEBOUNCE);
        let mut state = self.state();
        let generation = loop {
            if cancelled.load(Ordering::Relaxed) {
                return None;
            }
            if state.missing.as_ref() == Some(&request.program) {
                return Some(Arc::default());
            }
            if let Some((known, found)) = state.results.get(path)
                && known == request
            {
                return Some(found.clone());
            }
            let is_settled = begins.is_none_or(|begins| Instant::now() >= begins);
            if is_settled && state.running.insert(path.into()) {
                break state.generation;
            }
            let waited = self.finished.wait_timeout(state, TICK);
            state = waited.unwrap_or_else(PoisonError::into_inner).0;
        };
        drop(state);
        let _running = Running { owner: self, path };

        let found: Arc<[Finding]> = match run(request, cancelled) {
            Ok(found) => found.into(),
            Err(Unusable::Cancelled) => return None,
            Err(Unusable::Because(reason, message)) => {
                let mut state = self.state();
                if reason == MISSING && state.generation == generation {
                    state.missing = Some(request.program.clone());
                }
                let is_new = state.reported.insert(reason);
                drop(state);
                if is_new {
                    log!(Warning, "ShellCheck: {message}");
                }
                Arc::default()
            }
        };
        let mut state = self.state();
        if state.generation == generation {
            if state.results.len() >= MAX_RESULTS {
                state.results.clear();
            }
            // 使えなかったことも控え、同じ内容で起動し続けない。
            let result = (request.clone(), found.clone());
            state.results.insert(path.into(), result);
        }
        Some(found)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl State {
    fn forget(&mut self) {
        self.generation += 1;
        self.results.clear();
    }
}

/// 調べている印。途中で落ちても、待っているものに順を渡す。
struct Running<'a> {
    owner: &'a Shellcheck,
    path: &'a Path,
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.owner.state().running.remove(self.path);
        self.owner.finished.notify_all();
    }
}

const MISSING: &str = "missing";

/// 結果のない理由。
enum Unusable {
    Cancelled,
    /// 理由の種類と、記録する文。
    Because(&'static str, String),
}

fn run(request: &Request, cancelled: &AtomicBool) -> Result<Vec<Finding>, Unusable> {
    let Request {
        program,
        arguments,
        directory,
        source,
    } = request;
    log!(Debug, "ShellCheck: running {program:?} {arguments:?}");
    let mut call = Call::new(program).arguments(arguments);
    call.input = source.as_bytes().to_vec();
    call.directory.clone_from(directory);
    call.timeout = TIMEOUT;
    let because = |reason, message| Err(Unusable::Because(reason, message));
    // 誤りを見つけたときも 0 で終わらないので、終了コードでなく、出力を読めるかで決める。
    let finished = match process::run(call, cancelled) {
        Ok(finished) => finished,
        Err(Failure::Cancelled) => return Err(Unusable::Cancelled),
        Err(Failure::NotFound) => {
            let message = format!("disabled, as no executable was found at {program:?}");
            return because(MISSING, message);
        }
        Err(Failure::TimedOut) => {
            let message = format!("timed out after {} seconds", TIMEOUT.as_secs());
            return because("time", message);
        }
        Err(Failure::TooLarge) => return because("size", "the output is too large".into()),
        Err(Failure::TooMuchMemory) => {
            return because("memory", "stopped, as it used too much memory".into());
        }
        Err(Failure::Io(error)) => {
            return because("start", format!("cannot run {program:?}: {error}"));
        }
    };
    read(&finished.output, source).or_else(|error| {
        let status = finished.status;
        let errors: String = finished.errors.trim().chars().take(500).collect();
        because(
            "output",
            format!("cannot read the output ({error}; {status}): {errors}"),
        )
    })
}
