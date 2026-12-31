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
        None => bash_taso_lsp::server::run(),
        Some(argument) if argument == "start" => bash_taso_lsp::server::run(),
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
