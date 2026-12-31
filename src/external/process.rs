//! 外部のコマンドの実行。時間とメモリと出力の量に上限があり、途中で取り消せる。
//!
//! シェルを通さず、引数の配列で渡す。止めるときは、コマンドの起動した子孫ごと止める。

use std::env;
use std::ffi::{OsStr, OsString};
use std::io::{self, Read, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::thread;
use std::time::{Duration, Instant};

use super::executables::is_executable;

/// 取り消しを確かめる間隔。
const TICK: Duration = Duration::from_millis(10);

/// 止めるように頼んでから、無理に止めるまでの時間。
const GRACE: Duration = Duration::from_millis(500);

/// メモリの使用量を初めに見るまでの時間。普通のコマンドは、それまでに終わる。
const FIRST_LOOK: Duration = Duration::from_millis(500);

/// メモリの使用量を見る間隔。
const LOOK: Duration = Duration::from_millis(250);

/// 起動するコマンド。
pub struct Call {
    /// 名前だけなら、`PATH` の絶対パスの項目から探す。
    pub program: OsString,
    pub arguments: Vec<OsString>,
    /// 標準入力に書くもの。
    pub input: Vec<u8>,
    /// 動かすディレクトリ。なければ、サーバーと同じ。
    pub directory: Option<PathBuf>,
    /// 足す環境変数。
    pub variables: Vec<(OsString, OsString)>,
    pub timeout: Duration,
    /// 標準出力の大きさの上限。
    pub max_output: usize,
    /// 子孫と合わせた、メモリの使用量の上限。ときどき見るので、少しの間は超えうる。Windows では見ない。
    pub max_memory: u64,
}

impl Call {
    pub fn new(program: impl Into<OsString>) -> Self {
        Self {
            program: program.into(),
            arguments: Vec::new(),
            input: Vec::new(),
            directory: None,
            variables: Vec::new(),
            timeout: Duration::from_secs(10),
            max_output: 16 << 20,
            max_memory: 2 << 30,
        }
    }

    #[must_use]
    pub fn arguments(mut self, arguments: impl IntoIterator<Item = impl AsRef<OsStr>>) -> Self {
        let arguments = arguments.into_iter();
        self.arguments
            .extend(arguments.map(|argument| argument.as_ref().to_owned()));
        self
    }
}

/// 終わったコマンド。
#[derive(Debug)]
pub struct Finished {
    pub status: ExitStatus,
    pub output: Vec<u8>,
    /// 標準エラー。長ければ、初めだけ。
    pub errors: String,
}

/// 終わりまで動かせなかった理由。
#[derive(Debug)]
pub enum Failure {
    /// コマンドがない。
    NotFound,
    Cancelled,
    TimedOut,
    /// 標準出力が、上限を超えた。
    TooLarge,
    /// メモリの使用量が、上限を超えた。
    TooMuchMemory,
    Io(io::Error),
}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::NotFound => Self::NotFound,
            _ => Self::Io(error),
        }
    }
}

/// `call` を動かし、終わるまで待つ。
///
/// # Errors
///
/// 起動できないか、終わる前に止めたとき。終了コードが 0 でないのは、誤りとしない。
pub fn run(call: Call, cancelled: &AtomicBool) -> Result<Finished, Failure> {
    let is_cancelled = || cancelled.load(Ordering::Relaxed);
    if is_cancelled() {
        return Err(Failure::Cancelled);
    }
    let deadline = Instant::now() + call.timeout;
    // 起動の誤りでは、コマンドがないのと見分けられない。
    if let Some(directory) = call.directory.as_ref().filter(|path| !path.is_dir()) {
        let message = format!("{} is not a directory", directory.display());
        return Err(Failure::Io(io::Error::other(message)));
    }
    let path = absolute(&env::var_os("PATH").unwrap_or_else(|| DEFAULT_PATH.into()));
    let program = located(&call.program, &path).ok_or(Failure::NotFound)?;
    let mut command = Command::new(program);
    command
        .args(&call.arguments)
        .env("PATH", path)
        .envs(call.variables)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(directory) = &call.directory {
        command.current_dir(directory);
    }
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut running = Running {
        child: command.spawn()?,
        is_done: false,
    };

    let child = &mut running.child;
    if let Some(mut input) = child.stdin.take() {
        // 読まずに終わるコマンドもあるので、書けなくてよい。
        let written = call.input;
        thread::Builder::new()
            .name("child input".into())
            .spawn(move || input.write_all(&written).ok())?;
    }
    let output = collect(child.stdout.take(), call.max_output.saturating_add(1))?;
    let errors = collect(child.stderr.take(), 64 << 10)?;

    // 子孫がパイプを持ったまま残ることがあるので、出力の終わりと、コマンドの終わりを、別に見る。
    let mut found = None;
    let mut ended = None;
    let mut next_look = Instant::now() + FIRST_LOOK;
    let status = loop {
        if is_cancelled() {
            return Err(Failure::Cancelled);
        }
        if Instant::now() >= deadline {
            return Err(Failure::TimedOut);
        }
        if ended.is_none() && Instant::now() >= next_look {
            if running.memory().is_some_and(|used| used > call.max_memory) {
                return Err(Failure::TooMuchMemory);
            }
            next_look = Instant::now() + LOOK;
        }
        if found.is_none() {
            match output.recv_timeout(TICK) {
                Ok(read) => found = Some(read),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => found = Some(Vec::new()),
            }
            let is_too_large = |found: &Vec<u8>| found.len() > call.max_output;
            if found.as_ref().is_some_and(is_too_large) {
                return Err(Failure::TooLarge);
            }
        }
        if ended.is_none() && running.has_ended()? {
            ended = Some(Instant::now());
        }
        match ended {
            Some(_) if found.is_some() => break running.finish()?,
            // 残った子孫を止めると、出力が閉じて、それまでに書いたものが届く。
            Some(at) if at.elapsed() >= GRACE => running.stop_descendants(),
            None if found.is_some() => thread::sleep(Duration::from_millis(1)),
            _ => {}
        }
    };
    let errors = errors.recv_timeout(GRACE).unwrap_or_default();
    Ok(Finished {
        status,
        output: found.unwrap_or_default(),
        errors: String::from_utf8_lossy(&errors).into_owned(),
    })
}

/// `PATH` がないときに使うもの。
const DEFAULT_PATH: &str = "/usr/bin:/bin";

/// `path` の、絶対パスの項目だけ。
///
/// 相対の項目（`.` や空）は、作業フォルダーや文書のディレクトリを指し、信用できないものを動かしてしまう。
fn absolute(path: &OsStr) -> OsString {
    let directories = env::split_paths(path).filter(|directory| directory.is_absolute());
    env::join_paths(directories).unwrap_or_default()
}

/// `program` の場所。名前だけなら `path` から探し、パスならそのまま。
fn located(program: &OsStr, path: &OsStr) -> Option<PathBuf> {
    let program = Path::new(program);
    if program.components().count() != 1 || program.is_absolute() {
        return Some(program.into());
    }
    let mut name = program.as_os_str().to_owned();
    if cfg!(windows) && program.extension().is_none() {
        name.push(".exe");
    }
    let candidates = env::split_paths(path).map(|directory| directory.join(&name));
    // 空の `path` も、空の項目が 1 つあるものとして読まれる。
    let mut candidates = candidates.filter(|candidate| candidate.is_absolute());
    candidates.find(|candidate| is_executable(candidate))
}

/// `source` の初めの `limit` までを、別のスレッドで読む。
fn collect(
    source: Option<impl Read + Send + 'static>,
    limit: usize,
) -> io::Result<Receiver<Vec<u8>>> {
    let (sender, receiver) = channel();
    if let Some(mut source) = source {
        thread::Builder::new()
            .name("child output".into())
            .spawn(move || {
                let mut found = Vec::new();
                let mut wanted = source.by_ref().take(limit as u64);
                wanted.read_to_end(&mut found).ok();
                sender.send(found).ok();
                // 閉じると、まだ書いているコマンドが止まってしまう。
                io::copy(&mut source, &mut io::sink()).ok();
            })?;
    }
    Ok(receiver)
}

/// 動いているコマンド。終わる前に手放すと、子孫ごと止める。
///
/// 終わりを見届ける（`wait`）と、その番号は、ほかのプロセスに使い回されうる。子孫をまとめて止めるのは、
/// 必ずその前にする。
struct Running {
    child: Child,
    is_done: bool,
}

impl Running {
    /// 子孫と合わせた、メモリの使用量。分からなければ `None`。
    #[cfg(unix)]
    fn memory(&self) -> Option<u64> {
        let mut command = Command::new("/bin/ps");
        command.args(["-A", "-o", "pgid=", "-o", "rss="]);
        let listed = command.stdin(Stdio::null()).stderr(Stdio::null()).output();
        let listed = String::from_utf8(listed.ok()?.stdout).ok()?;
        let group = self.child.id().to_string();
        let used = listed.lines().filter_map(|line| {
            let mut columns = line.split_whitespace();
            // 単位は 1024 バイト。
            let is_own = columns.next() == Some(&*group);
            columns.next().filter(|_| is_own)?.parse::<u64>().ok()
        });
        Some(used.sum::<u64>() * 1024)
    }

    #[cfg(not(unix))]
    #[expect(clippy::unused_self, reason = "Unix と形を揃える")]
    fn memory(&self) -> Option<u64> {
        None
    }

    /// コマンドそのものが終わったか。まだ見届けない。
    #[cfg(unix)]
    fn has_ended(&mut self) -> io::Result<bool> {
        use rustix::process::{Pid, WaitId, WaitIdOptions, waitid};

        let id = WaitId::Pid(Pid::from_child(&self.child));
        let options = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
        Ok(waitid(id, options)?.is_some())
    }

    #[cfg(not(unix))]
    fn has_ended(&mut self) -> io::Result<bool> {
        Ok(self.child.try_wait()?.is_some())
    }

    /// 終わったコマンドの、残した子孫を止め、終わりを見届ける。
    fn finish(&mut self) -> io::Result<ExitStatus> {
        self.stop_descendants();
        let status = self.child.wait()?;
        self.is_done = true;
        Ok(status)
    }

    fn stop_descendants(&self) {
        #[cfg(unix)]
        {
            let id = rustix::process::Pid::from_child(&self.child);
            rustix::process::kill_process_group(id, rustix::process::Signal::KILL).ok();
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if self.is_done {
            return;
        }
        #[cfg(unix)]
        {
            let id = rustix::process::Pid::from_child(&self.child);
            rustix::process::kill_process_group(id, rustix::process::Signal::TERM).ok();
            let deadline = Instant::now() + GRACE;
            while Instant::now() < deadline && !self.has_ended().unwrap_or(true) {
                thread::sleep(TICK);
            }
        }
        // 先に終わったコマンドの、残した子孫も止める。
        self.stop_descendants();
        self.child.kill().ok();
        self.child.wait().ok();
    }
}
