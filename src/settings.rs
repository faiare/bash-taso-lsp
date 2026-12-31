// Ported from bash-language-server (MIT, Copyright (c) 2018 Mads Hartmann): server/src/config.ts @ e80ae931e3c85188594d8c2600036d62d3dec245
//! 設定。項目の名前と既定値は、本家の `bashIde` の節と同じ。
//!
//! 環境変数、`initializationOptions`、`workspace/configuration` の順に反映する。

use std::env;

use serde_json::{Map, Value};

use crate::log::Level;

/// 相手に尋ねる設定の名前。
pub const SECTION: &str = "bashIde";

pub const DEFAULT_GLOB: &str = "**/*@(.sh|.inc|.bash|.command)";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    /// 裏で読むファイルの数の上限。0 なら読まない。
    pub background_analysis_max_files: usize,
    /// 裏で読まないファイルの glob。`source` されるか開かれれば読む。
    pub background_analysis_ignore: Vec<String>,
    /// 行き先の分からない `source` を知らせる。`include_all_workspace_symbols` なら知らせない。
    pub enable_source_error_diagnostics: bool,
    /// 裏で読むファイルの glob。
    pub glob_pattern: String,
    /// explainshell のサーバー。空なら通信しない。
    pub explainshell_endpoint: String,
    pub log_level: Option<Level>,
    /// `source` でつながらないファイルの宣言も使う。
    pub include_all_workspace_symbols: bool,
    /// ShellCheck に `--external-sources` を付ける。
    pub shellcheck_external_sources: bool,
    pub shellcheck_arguments: Vec<String>,
    /// 空なら ShellCheck を使わない。
    pub shellcheck_path: String,
    pub shfmt: Shfmt,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shfmt {
    /// 空なら整形しない。
    pub path: String,
    pub additional_arguments: Vec<String>,
    /// `.editorconfig` の、shfmt のための項目を使わない。
    pub ignore_editorconfig: bool,
    /// `auto`・`bash`・`posix`・`mksh`・`bats`。
    pub language_dialect: String,
    pub binary_next_line: bool,
    pub case_indent: bool,
    pub func_next_line: bool,
    pub keep_padding: bool,
    pub simplify_code: bool,
    pub space_redirects: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            background_analysis_max_files: 500,
            background_analysis_ignore: ["**/node_modules/**", "**/.git/**"].map(Into::into).into(),
            enable_source_error_diagnostics: false,
            glob_pattern: DEFAULT_GLOB.into(),
            explainshell_endpoint: String::new(),
            log_level: None,
            include_all_workspace_symbols: false,
            shellcheck_external_sources: true,
            shellcheck_arguments: Vec::new(),
            shellcheck_path: "shellcheck".into(),
            shfmt: Shfmt::default(),
        }
    }
}

impl Default for Shfmt {
    fn default() -> Self {
        Self {
            path: "shfmt".into(),
            additional_arguments: Vec::new(),
            ignore_editorconfig: false,
            language_dialect: "auto".into(),
            binary_next_line: false,
            case_indent: false,
            func_next_line: false,
            keep_padding: false,
            simplify_code: false,
            space_redirects: false,
        }
    }
}

/// 読めない項目の名前と理由。
type Invalid = String;

impl Settings {
    /// `value` に書かれた項目だけを変えたもの。書かれていない項目は、いまのまま。
    ///
    /// # Errors
    ///
    /// 1 つでも読めない項目があるとき。本家と同じく、ほかの項目も使わない。
    pub fn with(&self, value: &Value) -> Result<Self, Invalid> {
        let object = value.as_object().ok_or("the settings are not an object")?;
        let mut settings = self.clone();
        let read = Reader { object, prefix: "" };
        let files = &mut settings.background_analysis_max_files;
        read.number("backgroundAnalysisMaxFiles", files)?;
        let ignored = &mut settings.background_analysis_ignore;
        read.list("backgroundAnalysisIgnore", ignored, false)?;
        let reports = &mut settings.enable_source_error_diagnostics;
        read.flag("enableSourceErrorDiagnostics", reports)?;
        read.text("globPattern", &mut settings.glob_pattern)?;
        read.text("explainshellEndpoint", &mut settings.explainshell_endpoint)?;
        let everything = &mut settings.include_all_workspace_symbols;
        read.flag("includeAllWorkspaceSymbols", everything)?;
        let external = &mut settings.shellcheck_external_sources;
        read.flag("shellcheckExternalSources", external)?;
        read.list(
            "shellcheckArguments",
            &mut settings.shellcheck_arguments,
            true,
        )?;
        read.text("shellcheckPath", &mut settings.shellcheck_path)?;
        let mut level = String::new();
        read.text("logLevel", &mut level)?;
        if !level.is_empty() {
            settings.log_level = Some(Level::of(&level).ok_or("`logLevel` is unknown")?);
        }

        match object.get("shfmt") {
            None => {}
            Some(Value::Object(object)) => {
                let shfmt = &mut settings.shfmt;
                let prefix = "shfmt.";
                let read = Reader { object, prefix };
                read.text("path", &mut shfmt.path)?;
                read.list("additionalArguments", &mut shfmt.additional_arguments, true)?;
                read.flag("ignoreEditorconfig", &mut shfmt.ignore_editorconfig)?;
                read.text("languageDialect", &mut shfmt.language_dialect)?;
                let dialects = ["auto", "bash", "posix", "mksh", "bats"];
                if !dialects.contains(&&*shfmt.language_dialect) {
                    return Err("`shfmt.languageDialect` is unknown".into());
                }
                read.flag("binaryNextLine", &mut shfmt.binary_next_line)?;
                read.flag("caseIndent", &mut shfmt.case_indent)?;
                read.flag("funcNextLine", &mut shfmt.func_next_line)?;
                read.flag("keepPadding", &mut shfmt.keep_padding)?;
                read.flag("simplifyCode", &mut shfmt.simplify_code)?;
                read.flag("spaceRedirects", &mut shfmt.space_redirects)?;
            }
            Some(_) => return Err("`shfmt` is not an object".into()),
        }
        Ok(settings)
    }

    /// 環境変数に書かれたもの。`get` は、環境変数の値を返す。
    ///
    /// # Errors
    ///
    /// 読めない値があるとき。
    pub fn from_environment(get: impl Fn(&str) -> Option<String>) -> Result<Self, Invalid> {
        let mut found = Map::new();
        let mut shfmt = Map::new();
        for (variable, name, kind) in VARIABLES {
            let Some(value) = get(variable) else {
                continue;
            };
            let value = match kind {
                Variable::Text => Value::String(value),
                Variable::Flag => Value::Bool(value == "true" || value == "1"),
                Variable::Number => {
                    let number = value.trim().parse::<u64>();
                    number
                        .map_err(|_| format!("`{variable}` is not a number"))?
                        .into()
                }
            };
            match name.strip_prefix("shfmt.") {
                Some(name) => shfmt.insert(name.into(), value),
                None => found.insert(name.into(), value),
            };
        }
        found.insert("shfmt".into(), Value::Object(shfmt));
        Self::default().with(&Value::Object(found))
    }

    /// サーバーの環境変数に書かれたもの。
    ///
    /// # Errors
    ///
    /// 読めない値があるとき。
    pub fn of_process() -> Result<Self, Invalid> {
        Self::from_environment(|name| env::var(name).ok())
    }

    /// 裏で読むファイルの組が、`other` と同じか。
    #[must_use]
    pub fn collects_like(&self, other: &Self) -> bool {
        self.background_analysis_max_files == other.background_analysis_max_files
            && self.background_analysis_ignore == other.background_analysis_ignore
            && self.glob_pattern == other.glob_pattern
    }
}

enum Variable {
    Text,
    Flag,
    Number,
}

/// 環境変数と、設定の項目。
const VARIABLES: [(&str, &str, Variable); 17] = [
    (
        "BACKGROUND_ANALYSIS_MAX_FILES",
        "backgroundAnalysisMaxFiles",
        Variable::Number,
    ),
    (
        "ENABLE_SOURCE_ERROR_DIAGNOSTICS",
        "enableSourceErrorDiagnostics",
        Variable::Flag,
    ),
    (
        "EXPLAINSHELL_ENDPOINT",
        "explainshellEndpoint",
        Variable::Text,
    ),
    ("GLOB_PATTERN", "globPattern", Variable::Text),
    (
        "INCLUDE_ALL_WORKSPACE_SYMBOLS",
        "includeAllWorkspaceSymbols",
        Variable::Flag,
    ),
    (
        "SHELLCHECK_ARGUMENTS",
        "shellcheckArguments",
        Variable::Text,
    ),
    (
        "SHELLCHECK_EXTERNAL_SOURCES",
        "shellcheckExternalSources",
        Variable::Flag,
    ),
    ("SHELLCHECK_PATH", "shellcheckPath", Variable::Text),
    ("SHFMT_PATH", "shfmt.path", Variable::Text),
    (
        "SHFMT_IGNORE_EDITORCONFIG",
        "shfmt.ignoreEditorconfig",
        Variable::Flag,
    ),
    (
        "SHFMT_LANGUAGE_DIALECT",
        "shfmt.languageDialect",
        Variable::Text,
    ),
    (
        "SHFMT_BINARY_NEXT_LINE",
        "shfmt.binaryNextLine",
        Variable::Flag,
    ),
    ("SHFMT_CASE_INDENT", "shfmt.caseIndent", Variable::Flag),
    ("SHFMT_FUNC_NEXT_LINE", "shfmt.funcNextLine", Variable::Flag),
    ("SHFMT_KEEP_PADDING", "shfmt.keepPadding", Variable::Flag),
    ("SHFMT_SIMPLIFY_CODE", "shfmt.simplifyCode", Variable::Flag),
    (
        "SHFMT_SPACE_REDIRECTS",
        "shfmt.spaceRedirects",
        Variable::Flag,
    ),
];

struct Reader<'a> {
    object: &'a Map<String, Value>,
    prefix: &'static str,
}

impl Reader<'_> {
    fn read<T>(
        &self,
        name: &str,
        place: &mut T,
        expected: &str,
        read: impl Fn(&Value) -> Option<T>,
    ) -> Result<(), Invalid> {
        if let Some(value) = self.object.get(name) {
            let prefix = self.prefix;
            *place = read(value).ok_or_else(|| format!("`{prefix}{name}` is not {expected}"))?;
        }
        Ok(())
    }

    fn flag(&self, name: &str, place: &mut bool) -> Result<(), Invalid> {
        self.read(name, place, "a boolean", Value::as_bool)
    }

    fn number(&self, name: &str, place: &mut usize) -> Result<(), Invalid> {
        self.read(name, place, "a natural number", |value| {
            value.as_u64()?.try_into().ok()
        })
    }

    fn text(&self, name: &str, place: &mut String) -> Result<(), Invalid> {
        self.read(name, place, "a string", |value| {
            Some(value.as_str()?.trim().to_owned())
        })
    }

    /// `splits` なら、空白で区切った文字列も受け取り、空のものを除く。
    fn list(&self, name: &str, place: &mut Vec<String>, splits: bool) -> Result<(), Invalid> {
        self.read(name, place, "a list of strings", |value| {
            let items: Vec<&str> = match value {
                Value::String(text) if splits => text.split(' ').collect(),
                Value::Array(items) => items.iter().map(Value::as_str).collect::<Option<_>>()?,
                _ => return None,
            };
            if !splits {
                return Some(items.into_iter().map(Into::into).collect());
            }
            let items = items.into_iter().map(str::trim);
            Some(
                items
                    .filter(|item| !item.is_empty())
                    .map(Into::into)
                    .collect(),
            )
        })
    }
}
