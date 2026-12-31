// Ported from bash-language-server (MIT, Copyright (c) 2018 Mads Hartmann): server/src/util/shebang.ts @ e80ae931e3c85188594d8c2600036d62d3dec245
//! シェルの方言の判定。

/// 扱う方言。
const DIALECTS: [&str; 8] = ["sh", "bash", "dash", "ksh", "zsh", "csh", "ash", "busybox"];

/// ファイルの方言と、その根拠。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dialect<'a> {
    pub shebang: Option<&'a str>,
    /// `# shellcheck shell=…`。
    pub directive: Option<&'a str>,
    /// 扱わないシェルなら `None`。根拠がなければ `bash`。
    pub name: Option<&'static str>,
}

impl<'a> Dialect<'a> {
    /// `file` は、ファイルの名前かパスか URI。
    #[must_use]
    pub fn of(file: &str, source: &'a str) -> Self {
        let shebang = shebang(source);
        let directive = directive(source);
        let by_name = file.ends_with(".zsh").then_some("zsh");
        let found = directive.or(shebang).or(by_name).unwrap_or("bash");
        Self {
            shebang,
            directive,
            name: DIALECTS.into_iter().find(|name| *name == found),
        }
    }
}

/// `#!/bin/bash`・`#!/usr/bin/env -S bash` などの、シェルの名前。
fn shebang(source: &str) -> Option<&str> {
    let line = source.strip_prefix("#!")?.lines().next()?.trim();
    // 最初の空白までが、パス。
    let (path, rest) = line.split_once(' ').unwrap_or((line, ""));
    let (_, program) = path.strip_prefix('/').map(|_| path)?.rsplit_once('/')?;
    let program = if program == "env" {
        let rest = rest.trim_start_matches(' ');
        let rest = match rest.strip_prefix("-S") {
            Some(after) if after.starts_with(' ') => after.trim_start_matches(' '),
            _ => rest,
        };
        // パスで書かれたものは、読み取らない。`env` は、扱わない名前。
        let name = rest.split([' ', '/']).next();
        name.filter(|name| !name.is_empty()).unwrap_or(program)
    } else {
        program
    };
    Some(program.trim()).filter(|program| !program.is_empty())
}

/// 初めのコメントと空行の中の、`# shellcheck shell=…`。
fn directive(source: &str) -> Option<&str> {
    for line in source.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let written = line.strip_prefix('#')?.trim_start();
        let Some(items) = written.strip_prefix("shellcheck") else {
            continue;
        };
        if !items.starts_with(char::is_whitespace) {
            continue;
        }
        let mut items = items.split_whitespace();
        let shell = items.find_map(|item| item.strip_prefix("shell="));
        let shell = shell.map(|shell| {
            let is_word = |letter: char| letter.is_ascii_alphanumeric() || letter == '_';
            shell
                .split(|letter| !is_word(letter))
                .next()
                .unwrap_or_default()
        });
        if let Some(shell) = shell.filter(|shell| !shell.is_empty()) {
            return Some(shell);
        }
    }
    None
}
