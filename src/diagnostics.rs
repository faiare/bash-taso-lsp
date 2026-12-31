// Ported from bash-language-server (MIT, Copyright (c) 2018 Mads Hartmann): server/src/shellcheck/config.ts, server/src/analyser.ts @ e80ae931e3c85188594d8c2600036d62d3dec245
//! 知らせる誤り。ShellCheck の見つけたものと、行き先の分からない `source`。

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::external::shellcheck::{Finding, Level};
use crate::folders::Folders;
use crate::settings::Settings;
use crate::sourcing::{self, Finder, Wanted};
use crate::syntax::Tree;
use crate::text::TextRange;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub range: TextRange,
    pub severity: Severity,
    /// ShellCheck の規則の番号。このサーバーの見つけたものにはない。
    pub code: Option<u32>,
    pub message: String,
    /// 使われていない所か。
    pub is_unnecessary: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
    Information,
    Hint,
}

/// 使われていない変数を知らせる規則。
const UNUSED: u32 = 2034;

impl From<&Finding> for Diagnostic {
    fn from(finding: &Finding) -> Self {
        Self {
            range: finding.range,
            severity: match finding.level {
                Level::Error => Severity::Error,
                Level::Warning => Severity::Warning,
                Level::Info => Severity::Information,
                Level::Style => Severity::Hint,
            },
            code: Some(finding.code),
            message: finding.message.clone(),
            is_unnecessary: finding.code == UNUSED,
        }
    }
}

/// 行き先の分からない `source`。設定 `enableSourceErrorDiagnostics` が真のときだけ調べる。
///
/// 索引は開いていないファイルでは古いことがあるので、`tree` から探し直す。
#[must_use]
pub fn unresolved_sources(
    path: &Path,
    tree: &Tree,
    settings: &Settings,
    folders: &Folders,
    cancelled: &AtomicBool,
) -> Vec<Diagnostic> {
    // ワークスペース全体の宣言を使うなら、`source` をたどれなくてもよい。
    if !settings.enable_source_error_diagnostics || settings.include_all_workspace_symbols {
        return Vec::new();
    }
    let finder = Finder::new(path, folders.root_of(path));
    let commands = sourcing::commands(tree, sourcing::is_bats(path)).into_iter();
    let commands = commands.take_while(|_| !cancelled.load(Ordering::Relaxed));
    let unresolved = commands.filter(|command| finder.find(&command.wanted).is_none());
    let found = unresolved.map(|command| {
        let cause = match command.wanted {
            Wanted::Path(_) => "failed to resolve path",
            Wanted::Dynamic => "non-constant source not supported",
        };
        Diagnostic {
            range: command.range,
            severity: Severity::Information,
            code: None,
            message: format!(
                "Source command could not be analyzed: {cause}.\n
Consider adding a ShellCheck directive above this line to fix or ignore this:
# shellcheck source=/my-file.sh # specify the file to source
# shellcheck source-path=my_script_folder # specify the folder to search in
# shellcheck source=/dev/null # to ignore the error

Disable this message by changing the configuration option \"enableSourceErrorDiagnostics\""
            ),
            is_unnecessary: false,
        }
    });
    found.collect()
}
