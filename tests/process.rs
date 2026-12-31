//! 外部のコマンドの実行。

#![cfg(unix)]

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};
use std::{fs, process};

use bash_taso_lsp::external::process::{Call, Failure, Finished, run};

fn shell(script: &str) -> Call {
    Call::new("/bin/sh").arguments(["-c", script])
}

fn finish(call: Call) -> Finished {
    run(call, &AtomicBool::new(false)).unwrap()
}

fn output(call: Call) -> String {
    String::from_utf8(finish(call).output).unwrap()
}

/// `work` が、`limit` より早く終わるか。
fn within<T>(limit: Duration, work: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let result = work();
    let elapsed = start.elapsed();
    assert!(elapsed < limit, "{elapsed:?}");
    result
}

#[test]
fn the_output_and_the_status_are_returned() {
    let finished = finish(shell("echo out; echo err >&2; exit 3"));
    assert_eq!(finished.output, b"out\n");
    assert_eq!(finished.errors, "err\n");
    assert_eq!(finished.status.code(), Some(3));
}

/// 引数は、シェルに読まれない。
#[test]
fn arguments_are_passed_as_they_are() {
    let arguments = ["$(echo x)", "a b", "", "*", "'\"", "あ"];
    let call = Call::new("/usr/bin/printf").arguments(["[%s]"]);
    let expected: String = arguments.map(|one| format!("[{one}]")).concat();
    assert_eq!(output(call.arguments(arguments)), expected);
}

#[test]
fn input_directory_and_variables_are_given() {
    let mut call = shell("cat; pwd -P; printf %s \"$GIVEN\"");
    // パイプに 1 度に入る大きさを超えても、詰まらない。
    call.input = "x".repeat(1 << 20).into_bytes();
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .canonicalize()
        .unwrap();
    call.directory = Some(directory.clone());
    call.variables = vec![("GIVEN".into(), "value".into())];
    let output = output(call);
    let rest = output.trim_start_matches('x');
    assert_eq!(output.len() - rest.len(), 1 << 20);
    assert_eq!(rest, format!("{}\nvalue", directory.display()));

    // 読まずに終わるコマンド。
    let mut call = shell("exec <&-; echo done");
    call.input = vec![0; 1 << 20];
    assert_eq!(finish(call).output, b"done\n");
}

#[test]
fn missing_commands_and_directories_are_told_apart() {
    let never = AtomicBool::new(false);
    let missing = Call::new("bash-taso-lsp-no-such-command");
    assert!(matches!(run(missing, &never), Err(Failure::NotFound)));
    let mut call = shell("true");
    call.directory = Some("/no/such/directory".into());
    let failure = run(call, &never).unwrap_err();
    assert!(matches!(failure, Failure::Io(_)), "{failure:?}");
    let plain = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let failure = run(Call::new(plain), &never).unwrap_err();
    assert!(matches!(failure, Failure::Io(_)), "{failure:?}");
}

#[test]
fn slow_commands_are_stopped() {
    let mut call = shell("sleep 30");
    call.timeout = Duration::from_millis(200);
    let failure = within(Duration::from_secs(5), || {
        run(call, &AtomicBool::new(false)).unwrap_err()
    });
    assert!(matches!(failure, Failure::TimedOut), "{failure:?}");
}

#[test]
fn commands_can_be_cancelled() {
    let failure = run(shell("true"), &AtomicBool::new(true)).unwrap_err();
    assert!(matches!(failure, Failure::Cancelled), "{failure:?}");

    let cancelled = Arc::new(AtomicBool::new(false));
    let later = cancelled.clone();
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(100));
        later.store(true, Ordering::Relaxed);
    });
    // 止める頼みを聞かなくても、止める。
    let stubborn = shell("trap '' TERM; while :; do sleep 0.05; done");
    let failure = within(Duration::from_secs(5), || {
        run(stubborn, &cancelled).unwrap_err()
    });
    assert!(matches!(failure, Failure::Cancelled), "{failure:?}");
}

#[test]
fn output_that_is_too_large_is_refused() {
    let limited = |script: &str| {
        let mut call = shell(script);
        call.max_output = 1000;
        run(call, &AtomicBool::new(false))
    };
    let finished = limited("printf '%01000d' 0").unwrap();
    assert_eq!(finished.output.len(), 1000);
    let failure = within(Duration::from_secs(5), || limited("yes").unwrap_err());
    assert!(matches!(failure, Failure::TooLarge), "{failure:?}");
}

/// 子孫の使うものも数える。`/dev/zero` を `source` する文書では、ShellCheck が 1 秒に 1 GB ずつ使う。
#[test]
fn commands_that_use_too_much_memory_are_stopped() {
    let hungry = |limit| {
        let mut call = shell(
            "sh -c 'x=$(head -c 20000000 /dev/zero | tr \"\\0\" x); sleep 2; echo ${#x}' & wait",
        );
        call.max_memory = limit;
        run(call, &AtomicBool::new(false))
    };
    let (stopped, finished) = thread::scope(|scope| {
        let stopped = scope.spawn(|| within(Duration::from_secs(3), || hungry(10 << 20)));
        let finished = scope.spawn(|| hungry(2 << 30));
        (stopped.join().unwrap(), finished.join().unwrap())
    });
    let failure = stopped.unwrap_err();
    assert!(matches!(failure, Failure::TooMuchMemory), "{failure:?}");
    assert_eq!(finished.unwrap().output, b"20000000\n");
}

/// 標準エラーが長くても、書いているコマンドを止めない。
#[test]
fn long_errors_do_not_stop_the_command() {
    let script = "yes | head -c 1000000 >&2 && echo written; echo end";
    let finished = finish(shell(script));
    assert_eq!(finished.output, b"written\nend\n");
    assert!(finished.status.success());
    assert!((1000..=64 << 10).contains(&finished.errors.len()));
}

fn is_alive(id: &str) -> bool {
    let status = process::Command::new("/bin/kill")
        .args(["-0", id])
        .stderr(process::Stdio::null())
        .status();
    status.unwrap().success()
}

/// コマンドの起動したものも、一緒に止める。
#[test]
fn descendants_are_stopped_too() {
    let file = Path::new(env!("CARGO_TARGET_TMPDIR")).join("process-descendant");
    fs::remove_file(&file).ok();
    let mut call = shell("sh -c 'trap \"\" TERM; echo $$ >\"$FILE\"; sleep 30; sleep 30' & wait");
    call.variables = vec![("FILE".into(), file.clone().into())];
    call.timeout = Duration::from_secs(1);
    let failure = run(call, &AtomicBool::new(false)).unwrap_err();
    assert!(matches!(failure, Failure::TimedOut), "{failure:?}");
    let id = fs::read_to_string(&file).unwrap();
    // 親のない子は、少し遅れて片付けられる。
    let deadline = Instant::now() + Duration::from_secs(5);
    while is_alive(id.trim()) {
        assert!(Instant::now() < deadline, "{id} が残った");
        thread::sleep(Duration::from_millis(20));
    }
}

/// 出力を閉じて裏に残ったものも、コマンドが終われば止める。
#[test]
fn descendants_do_not_outlive_a_finished_command() {
    let finished = finish(shell(
        "sleep 30 </dev/null >/dev/null 2>&1 & echo $!; exit 3",
    ));
    assert_eq!(finished.status.code(), Some(3));
    let id = String::from_utf8(finished.output).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while is_alive(id.trim()) {
        assert!(Instant::now() < deadline, "{id} が残った");
        thread::sleep(Duration::from_millis(20));
    }
}

/// 残った子孫が出力を開いたままでも、コマンドが終われば、すぐに答える。
#[test]
fn a_finished_command_does_not_wait_for_its_descendants() {
    let finished = within(Duration::from_secs(5), || {
        finish(shell("sleep 30 & echo done"))
    });
    assert_eq!(finished.output, b"done\n");
    assert!(finished.status.success());
}
