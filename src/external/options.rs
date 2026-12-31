// Ported from bash-language-server (MIT, Copyright (c) 2018 Mads Hartmann): server/src/server.ts @ e80ae931e3c85188594d8c2600036d62d3dec245
//! bash-completion による、コマンドのオプション。
//!
//! bash-completion は、`--help` などを読むために、文書に書かれたコマンドを実行しうる。ただの名前だけを渡し、
//! 作業フォルダーの中のものを実行させない。

use std::env;
use std::ffi::OsStr;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use super::Tools;
use super::process::{Call, Failure, run};
use crate::folders::Folders;
use crate::log::log;
use crate::sourcing::without_tilde;

const SCRIPT: &str = include_str!("get-options.sh");

/// 打つ間に待たせてよい時間。普通は 0.3 秒ほど。
const TIMEOUT: Duration = Duration::from_secs(3);

const MAX_OUTPUT: usize = 1 << 20;

/// コマンド `name` の、`word` で始まるオプション。分からなければ空。
#[must_use]
pub fn options(
    tools: &Tools,
    folders: &Folders,
    name: &str,
    word: &str,
    cancelled: &AtomicBool,
) -> Vec<String> {
    // Windows では、bash が WSL などの、別の環境のものでありうる。
    if cfg!(windows) || !is_plain_name(name) || !is_plain_option(word) {
        return Vec::new();
    }
    if !tools.executables.contains(name) {
        return Vec::new();
    }
    let path = env::var_os("PATH").unwrap_or_default();
    let directories = trusted(&path, folders);
    let mut shells = directories.iter().map(|directory| directory.join("bash"));
    let (Some(shell), Ok(path)) = (
        shells.find(|shell| shell.is_file()),
        env::join_paths(&directories),
    ) else {
        return Vec::new();
    };
    let mut call =
        Call::new(shell).arguments(["--noprofile", "--norc", "-c", SCRIPT, "bash", name, word]);
    call.directory = Some("/".into());
    call.variables.push(("PATH".into(), path));
    call.timeout = TIMEOUT;
    call.max_output = MAX_OUTPUT;
    let output = match run(call, cancelled) {
        // bash-completion がなければ、失敗で終わる。
        Ok(finished) if finished.status.success() => finished.output,
        Ok(_) | Err(Failure::Cancelled) => return Vec::new(),
        Err(cause) => {
            log!(Warning, "cannot read the options of {name}: {cause:?}");
            return Vec::new();
        }
    };
    let output = String::from_utf8_lossy(&output);
    let mut found: Vec<String> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for option in output.split('\t').map(str::trim) {
        let is_option = option.starts_with(word) && !option.contains(char::is_control);
        if is_option && seen.insert(option) {
            found.push(option.to_owned());
        }
    }
    found
}

/// パスでもシェルの構文でもない、コマンドの名前か。
fn is_plain_name(name: &str) -> bool {
    let is_start = |letter: char| letter.is_ascii_alphanumeric() || letter == '_';
    name.starts_with(is_start) && name.chars().all(is_plain)
}

/// 書きかけのオプションか。補完の関数には、語を `eval` するものがある。
fn is_plain_option(word: &str) -> bool {
    word.starts_with('-') && word.chars().all(is_plain)
}

fn is_plain(letter: char) -> bool {
    letter.is_ascii_alphanumeric() || "_.+-".contains(letter)
}

/// `path` のうち、開いたプロジェクトの中のコマンドを指しえないディレクトリ。
fn trusted(path: &OsStr, folders: &Folders) -> Vec<PathBuf> {
    // リンクをたどって比べる。
    let folders = folders
        .iter()
        .filter_map(|folder| folder.canonicalize().ok());
    let folders: Vec<PathBuf> = folders.collect();
    let is_trusted = |directory: &PathBuf| {
        directory.is_absolute()
            && directory
                .canonicalize()
                .is_ok_and(|directory| !folders.iter().any(|folder| directory.starts_with(folder)))
    };
    env::split_paths(path)
        .map(|directory| directory.to_str().map(without_tilde).unwrap_or(directory))
        .filter(is_trusted)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_names_are_passed_on() {
        for name in ["cat", "git", "python3.12", "7z", "_tool", "my-tool", "g++"] {
            assert!(is_plain_name(name), "{name}");
        }
        for name in [
            "",
            "./cat",
            "../cat",
            "/tmp/cat",
            "bin/cat",
            ".cat",
            "-cat",
            "+cat",
            "cat --help",
            "cat\n",
            "cat\r",
            "cat\t",
            "cat\0",
            "cat\\name",
            "\"cat\"",
            "'cat'",
            "$COMMAND",
            "$(cat)",
            "`cat`",
            "cat;id",
            "écho",
        ] {
            assert!(!is_plain_name(name), "{name:?}");
        }
    }

    #[test]
    fn only_plain_options_are_passed_on() {
        for word in ["-", "--", "-l", "--line-b", "--no_color", "-std.x"] {
            assert!(is_plain_option(word), "{word}");
        }
        for word in [
            "", "l", "-$(id)", "-\\$(id)", "-`id`", "--a=~b", "-a b", "-a\n",
        ] {
            assert!(!is_plain_option(word), "{word:?}");
        }
    }
}
