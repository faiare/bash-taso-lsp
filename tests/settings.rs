//! 設定の読み方。

use bash_taso_lsp::log::Level;
use bash_taso_lsp::settings::{Settings, Shfmt};
use serde_json::{Value, json};

fn read(value: &Value) -> Settings {
    Settings::default().with(value).unwrap()
}

fn environment(variables: &[(&str, &str)]) -> Result<Settings, String> {
    Settings::from_environment(|name| {
        let mut variables = variables.iter();
        let found = variables.find(|(variable, _)| *variable == name);
        found.map(|(_, value)| (*value).to_owned())
    })
}

#[test]
fn defaults_are_those_of_bash_language_server() {
    let expected = Settings {
        background_analysis_max_files: 500,
        background_analysis_ignore: vec!["**/node_modules/**".into(), "**/.git/**".into()],
        enable_source_error_diagnostics: false,
        glob_pattern: "**/*@(.sh|.inc|.bash|.command)".into(),
        explainshell_endpoint: String::new(),
        log_level: None,
        include_all_workspace_symbols: false,
        shellcheck_external_sources: true,
        shellcheck_arguments: vec![],
        shellcheck_path: "shellcheck".into(),
        shfmt: Shfmt {
            path: "shfmt".into(),
            additional_arguments: vec![],
            ignore_editorconfig: false,
            language_dialect: "auto".into(),
            binary_next_line: false,
            case_indent: false,
            func_next_line: false,
            keep_padding: false,
            simplify_code: false,
            space_redirects: false,
        },
    };
    assert_eq!(Settings::default(), expected);
    assert_eq!(read(&json!({})), expected);
    assert_eq!(environment(&[]).unwrap(), expected);
}

#[test]
fn every_item_is_read() {
    let settings = read(&json!({
        "backgroundAnalysisMaxFiles": 1,
        "backgroundAnalysisIgnore": ["**/build/**"],
        "enableSourceErrorDiagnostics": true,
        "explainshellEndpoint": " localhost:8080 ",
        "globPattern": "**/*@(.sh)",
        "includeAllWorkspaceSymbols": true,
        "logLevel": "debug",
        "shellcheckArguments": " -e SC2001  -e SC2002 ",
        "shellcheckExternalSources": false,
        "shellcheckPath": "",
        "shfmt": {
            "additionalArguments": ["-i", " 2 ", ""],
            "binaryNextLine": true,
            "caseIndent": true,
            "funcNextLine": true,
            "ignoreEditorconfig": true,
            "keepPadding": true,
            "languageDialect": "posix",
            "path": "myshfmt",
            "simplifyCode": true,
            "spaceRedirects": true,
        },
    }));
    let expected = Settings {
        background_analysis_max_files: 1,
        background_analysis_ignore: vec!["**/build/**".into()],
        enable_source_error_diagnostics: true,
        glob_pattern: "**/*@(.sh)".into(),
        explainshell_endpoint: "localhost:8080".into(),
        log_level: Some(Level::Debug),
        include_all_workspace_symbols: true,
        shellcheck_external_sources: false,
        shellcheck_arguments: ["-e", "SC2001", "-e", "SC2002"].map(Into::into).into(),
        shellcheck_path: String::new(),
        shfmt: Shfmt {
            path: "myshfmt".into(),
            additional_arguments: vec!["-i".into(), "2".into()],
            ignore_editorconfig: true,
            language_dialect: "posix".into(),
            binary_next_line: true,
            case_indent: true,
            func_next_line: true,
            keep_padding: true,
            simplify_code: true,
            space_redirects: true,
        },
    };
    assert_eq!(settings, expected);
}

#[test]
fn only_written_items_change() {
    let before = read(&json!({"shellcheckPath": "a", "shfmt": {"path": "b", "caseIndent": true}}));
    let after = before.with(&json!({
        "clientSetting": true,
        "backgroundAnalysisMaxFiles": 0,
        "shfmt": {"clientSetting": 1, "path": " c "},
    }));
    let mut expected = before.clone();
    expected.background_analysis_max_files = 0;
    expected.shfmt.path = "c".into();
    assert_eq!(after.unwrap(), expected);
}

/// 1 つでも読めなければ、どれも使わない。
#[test]
fn unreadable_items_are_named() {
    for (value, named) in [
        (json!([]), "object"),
        (
            json!({"backgroundAnalysisMaxFiles": -1}),
            "backgroundAnalysisMaxFiles",
        ),
        (
            json!({"backgroundAnalysisMaxFiles": 1.5}),
            "backgroundAnalysisMaxFiles",
        ),
        (
            json!({"backgroundAnalysisIgnore": "a"}),
            "backgroundAnalysisIgnore",
        ),
        (json!({"globPattern": null}), "globPattern"),
        (json!({"shellcheckArguments": [1]}), "shellcheckArguments"),
        (
            json!({"shellcheckExternalSources": "true"}),
            "shellcheckExternalSources",
        ),
        (json!({"logLevel": "loud"}), "logLevel"),
        (json!({"shfmt": []}), "shfmt"),
        (json!({"shfmt": {"caseIndent": 1}}), "shfmt.caseIndent"),
        (
            json!({"shfmt": {"languageDialect": "fish"}}),
            "shfmt.languageDialect",
        ),
    ] {
        let error = Settings::default().with(&value).unwrap_err();
        assert!(error.contains(named), "{value}: {error}");
    }
}

#[test]
fn environment_variables_are_read() {
    let settings = environment(&[
        ("BACKGROUND_ANALYSIS_MAX_FILES", "1"),
        ("EXPLAINSHELL_ENDPOINT", "localhost:8080"),
        ("GLOB_PATTERN", "*.*"),
        ("SHELLCHECK_ARGUMENTS", " -e SC2001  -e SC2002 "),
        ("SHELLCHECK_PATH", "/path/to/shellcheck"),
        ("SHFMT_CASE_INDENT", "true"),
        ("SHFMT_LANGUAGE_DIALECT", "bash"),
        ("SHFMT_PATH", "/path/to/shfmt"),
    ]);
    let mut expected = Settings {
        background_analysis_max_files: 1,
        explainshell_endpoint: "localhost:8080".into(),
        glob_pattern: "*.*".into(),
        shellcheck_arguments: ["-e", "SC2001", "-e", "SC2002"].map(Into::into).into(),
        shellcheck_path: "/path/to/shellcheck".into(),
        ..Settings::default()
    };
    expected.shfmt.case_indent = true;
    expected.shfmt.language_dialect = "bash".into();
    expected.shfmt.path = "/path/to/shfmt".into();
    assert_eq!(settings.unwrap(), expected);

    // 空の文字列は、使わないという意味。
    let settings = environment(&[("SHELLCHECK_PATH", ""), ("SHFMT_PATH", "")]).unwrap();
    assert_eq!(
        (&*settings.shellcheck_path, &*settings.shfmt.path),
        ("", "")
    );
    for (value, expected) in [("true", true), ("1", true), ("0", false), ("false", false)] {
        let settings = environment(&[("INCLUDE_ALL_WORKSPACE_SYMBOLS", value)]).unwrap();
        assert_eq!(settings.include_all_workspace_symbols, expected, "{value}");
    }
    let error = environment(&[("BACKGROUND_ANALYSIS_MAX_FILES", "many")]).unwrap_err();
    assert!(error.contains("BACKGROUND_ANALYSIS_MAX_FILES"), "{error}");
}

#[test]
fn only_the_items_about_files_change_what_is_collected() {
    let settings = Settings::default();
    let is_same = |value: Value| settings.collects_like(&read(&value));
    assert!(is_same(
        json!({"shellcheckPath": "", "includeAllWorkspaceSymbols": true})
    ));
    assert!(!is_same(json!({"globPattern": "*"})));
    assert!(!is_same(json!({"backgroundAnalysisMaxFiles": 1})));
    assert!(!is_same(json!({"backgroundAnalysisIgnore": []})));
}
