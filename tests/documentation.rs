//! `help` による説明。man のものは、偽のコマンドを使うので `tests/hover.rs` で確かめる。
#![cfg(unix)]

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use bash_taso_lsp::documentation::documentation;
use bash_taso_lsp::external::Tools;

fn asked(word: &str) -> Option<Arc<str>> {
    documentation(&Tools::default(), word, &AtomicBool::new(false))
}

#[test]
fn builtins_and_reserved_words_are_explained() {
    for (word, expected) in [
        ("exit", "exit: exit [n]"),
        ("[", "[: [ arg... ]"),
        ("if", "if: if COMMANDS;"),
    ] {
        let found = asked(word).unwrap();
        assert!(found.starts_with(expected), "{word}: {found}");
        assert_eq!(&*found, found.trim());
    }
}

#[test]
fn words_that_are_not_commands_have_no_documentation() {
    for word in [
        "",
        "else",
        "fi",
        "ls foo",
        "ls\tfoo",
        "nosuchcommand-taso",
        // glob やオプションやシェルの構文として読まれない。
        "e*",
        "-m",
        "--help",
        "$(exit)",
        "exit;exit",
        "'exit'",
        "/",
        "/opt/bin/ls;printf injected",
        "/opt/bin/ls&printf",
        "/opt/bin/-k",
    ] {
        assert_eq!(asked(word), None, "{word}");
    }
}

#[test]
fn answers_are_shared_until_something_changes() {
    let tools = Tools::default();
    let going = AtomicBool::new(false);
    let first = documentation(&tools, "exit", &going).unwrap();
    let again = documentation(&tools, "exit", &going).unwrap();
    assert!(Arc::ptr_eq(&first, &again));
    tools.settings_changed();
    let fresh = documentation(&tools, "exit", &going).unwrap();
    assert!(!Arc::ptr_eq(&first, &fresh));
}

#[test]
fn cancelled_answers_are_not_kept() {
    let tools = Tools::default();
    assert_eq!(documentation(&tools, "exit", &AtomicBool::new(true)), None);
    assert!(documentation(&tools, "exit", &AtomicBool::new(false)).is_some());
}
