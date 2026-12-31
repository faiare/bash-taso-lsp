// Ported from bash-language-server (MIT, Copyright (c) 2018 Mads Hartmann): server/src/shfmt/index.ts @ e80ae931e3c85188594d8c2600036d62d3dec245
//! shfmt の実行。

use std::ffi::OsString;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use super::process::{self, Call, Failure};
use crate::editorconfig;
use crate::log::log;
use crate::settings;

/// 字下げの幅の上限。大きな値を頼まれても、結果が膨らみすぎないようにする。
const MAX_INDENT: u32 = 64;

/// 利用者と記録に見せる、shfmt の誤りの長さの上限。
const MAX_CAUSE: usize = 300;

/// shfmt についての控え。
#[derive(Default)]
pub struct Shfmt {
    /// 見つからないことを、記録に残した。保存のたびに整形する相手で、同じ記録を並べない。
    has_reported_missing: AtomicBool,
}

/// 相手の頼んだ字下げ。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Indent {
    Tabs,
    Spaces(u32),
}

/// 整形できなかった理由。
#[derive(Debug, PartialEq, Eq)]
pub enum Unformatted {
    /// 設定で使わないことにしているか、コマンドがない。
    Unavailable,
    /// 文書に構文の誤りがある。編集の途中では、よくある。
    Syntax,
    Cancelled,
    TimedOut,
    /// 結果が大きすぎる。
    TooLarge,
    /// 引数の誤りなど。値は、英語の説明。
    Failed(String),
}

impl Shfmt {
    /// 設定が変わった。
    pub fn forget(&self) {
        self.has_reported_missing.store(false, Ordering::Relaxed);
    }

    /// `source` を整形したもの。`file` は、ディスクの文書の絶対パス。
    ///
    /// # Errors
    ///
    /// 整形できないとき。
    pub fn run(
        &self,
        source: &str,
        file: Option<&Path>,
        indent: Indent,
        settings: &settings::Shfmt,
        cancelled: &AtomicBool,
    ) -> Result<String, Unformatted> {
        let program = &settings.path;
        if program.is_empty() {
            return Err(Unformatted::Unavailable);
        }
        let mut call = Call::new(program)
            .arguments(arguments(file, indent, settings))
            .arguments(["-"]);
        call.input = source.into();
        log!(Debug, "running {program:?} with {:?}", call.arguments);
        let finished = process::run(call, cancelled).map_err(|failure| match failure {
            Failure::NotFound => {
                if !self.has_reported_missing.swap(true, Ordering::Relaxed) {
                    log!(Warning, "cannot format: {program:?} is not found");
                }
                Unformatted::Unavailable
            }
            Failure::Cancelled => Unformatted::Cancelled,
            Failure::TimedOut => Unformatted::TimedOut,
            Failure::TooLarge => Unformatted::TooLarge,
            Failure::TooMuchMemory => Unformatted::Failed("it used too much memory".into()),
            Failure::Io(error) => Unformatted::Failed(error.to_string()),
        })?;
        if !finished.status.success() {
            let cause = finished.errors.lines().find(|line| !line.trim().is_empty());
            let cause: String = cause.unwrap_or_default().chars().take(MAX_CAUSE).collect();
            if is_about_source(&cause) {
                log!(Debug, "shfmt: {cause}");
                return Err(Unformatted::Syntax);
            }
            log!(Warning, "shfmt: {}: {cause}", finished.status);
            return Err(if cause.is_empty() {
                Unformatted::Failed(finished.status.to_string())
            } else {
                Unformatted::Failed(cause)
            });
        }
        let output = String::from_utf8(finished.output)
            .map_err(|_| Unformatted::Failed("the output is not in UTF-8".into()))?;
        // `additionalArguments` の `-l` などで、整形の結果を書かないとき。文書を空にしない。
        if output.is_empty() && !source.trim().is_empty() {
            return Err(Unformatted::Failed("the output is empty".into()));
        }
        Ok(output)
    }
}

/// 標準入力を読む `-` を除いた引数。
#[must_use]
pub fn arguments(file: Option<&Path>, indent: Indent, settings: &settings::Shfmt) -> Vec<OsString> {
    let mut arguments: Vec<OsString> = Vec::new();
    arguments.extend(settings.additional_arguments.iter().map(Into::into));
    let mut written = None;
    if let Some(file) = file.filter(|_| !settings.ignore_editorconfig) {
        // 方言の判定と、誤りの文に使われる。shfmt は、このファイルを読まない。
        let mut name = OsString::from("--filename=");
        name.push(file);
        arguments.push(name);
        written = of_editorconfig(file);
    }
    let settings = written.as_ref().unwrap_or(settings);

    // 字下げは、いつも相手に従う。`.editorconfig` の字下げは、相手が読んでいるはず。
    let width = match indent {
        Indent::Tabs => 0,
        Indent::Spaces(width) => width.clamp(1, MAX_INDENT),
    };
    arguments.push(format!("-i={width}").into());
    let flags = [
        (settings.binary_next_line, "-bn"),
        (settings.case_indent, "-ci"),
        (settings.func_next_line, "-fn"),
        (settings.keep_padding, "-kp"),
        (settings.simplify_code, "-s"),
        (settings.space_redirects, "-sr"),
    ];
    let flags = flags.iter().filter(|(is_on, _)| *is_on);
    arguments.extend(flags.map(|(_, flag)| flag.into()));
    if !settings.language_dialect.is_empty() {
        arguments.push(format!("-ln={}", settings.language_dialect).into());
    }
    arguments
}

/// `.editorconfig` に書かれた、shfmt のための設定。1 つもなければ `None`。
///
/// shfmt と同じく、1 つでもあれば、書かれていないものも相手の設定で補わない。
fn of_editorconfig(file: &Path) -> Option<settings::Shfmt> {
    let properties = editorconfig::properties(file);
    let names = [
        "binary_next_line",
        "switch_case_indent",
        "function_next_line",
        "keep_padding",
        "space_redirects",
        "shell_variant",
    ];
    if !names.iter().any(|name| properties.contains_key(*name)) {
        return None;
    }
    let is_on = |name: &str| {
        let value = properties.get(name);
        value.is_some_and(|value| value.eq_ignore_ascii_case("true"))
    };
    let dialect = properties.get("shell_variant");
    Some(settings::Shfmt {
        binary_next_line: is_on("binary_next_line"),
        case_indent: is_on("switch_case_indent"),
        func_next_line: is_on("function_next_line"),
        keep_padding: is_on("keep_padding"),
        space_redirects: is_on("space_redirects"),
        language_dialect: dialect.cloned().unwrap_or_default(),
        // `.editorconfig` には書けない。
        simplify_code: false,
        ..settings::Shfmt::default()
    })
}

/// shfmt の誤り `cause` が、文書の中の場所（`名前:行:列: `）を指すか。
fn is_about_source(cause: &str) -> bool {
    let is_number = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    let parts: Vec<&str> = cause.split(':').collect();
    parts
        .windows(3)
        .any(|parts| is_number(parts[0]) && is_number(parts[1]) && parts[2].starts_with(' '))
}
