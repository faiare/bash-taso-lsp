use std::env;
use std::io;
use std::process::ExitCode;

const HELP: &str = "\
Usage: bash-taso-lsp [start]

Speaks the Language Server Protocol over standard input and output.

Options:
  -h, --help     Print this help and exit
  -v, --version  Print the version and exit

Environment variables:
  BASH_IDE_LOG_LEVEL  error, warning, info (default) or debug";

fn main() -> io::Result<ExitCode> {
    let argument = env::args_os().nth(1);
    match argument.as_ref().map(|argument| argument.to_string_lossy()) {
        // `start` は、bash-language-server と同じ起動のしかた。
        None => serve(),
        Some(argument) if argument == "start" => serve(),
        Some(argument) if ["-v", "--version"].contains(&&*argument) => {
            println!("{}", env!("CARGO_PKG_VERSION"));
            Ok(ExitCode::SUCCESS)
        }
        Some(argument) if ["-h", "--help"].contains(&&*argument) => {
            println!("{HELP}");
            Ok(ExitCode::SUCCESS)
        }
        Some(argument) => {
            eprintln!("Unknown argument: {argument}\n\n{HELP}");
            Ok(ExitCode::from(2))
        }
    }
}

fn serve() -> io::Result<ExitCode> {
    #[cfg(target_os = "macos")]
    return_freed_memory();
    bash_taso_lsp::server::run()
}

/// 手放したメモリを OS に返すように、自分自身を起動し直す。
///
/// macOS の malloc は、手放した大きな領域を、使い回すために抱え続ける。大きな文書をいくつも開くと、閉じた
/// 後も数百 MB が残る。止める方法は、プロセスを始めるときの環境変数しかない。
#[cfg(target_os = "macos")]
fn return_freed_memory() {
    use std::os::unix::process::CommandExt;
    use std::process::Command;

    const LARGE_CACHE: &str = "MallocLargeCache";

    if env::var_os(LARGE_CACHE).is_some() {
        return;
    }
    if let Ok(program) = env::current_exe() {
        // プロセスの番号も標準入出力も変わらない。戻ってくるのは失敗したときだけで、そのまま続ける。
        let _ = Command::new(program)
            .args(env::args_os().skip(1))
            .env(LARGE_CACHE, "0")
            .exec();
    }
}
