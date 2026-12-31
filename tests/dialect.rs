//! シェルの方言の判定。

use bash_taso_lsp::dialect::Dialect;

fn name(file: &str, source: &str) -> Option<&'static str> {
    Dialect::of(file, source).name
}

#[test]
fn files_without_a_hint_are_bash() {
    let found = Dialect::of("", "");
    let expected = Dialect {
        shebang: None,
        directive: None,
        name: Some("bash"),
    };
    assert_eq!(found, expected);
    for source in [
        "#!",
        "#!\n",
        "#!bash",
        " #!/bin/sh",
        "#!/",
        "echo\n#!/bin/sh",
    ] {
        assert_eq!(name("a.sh", source), Some("bash"), "{source}");
    }
}

#[test]
fn shebangs_name_the_dialect() {
    for (source, expected) in [
        ("#!/bin/sh -", "sh"),
        ("#!/bin/sh", "sh"),
        ("#!/bin/env sh", "sh"),
        ("#!/usr/bin/env bash", "bash"),
        ("#!/usr/bin/env  bash", "bash"),
        ("#!/usr/bin/env -S bash -eu", "bash"),
        ("#!/bin/bash -u", "bash"),
        ("#! /bin/bash", "bash"),
        ("#! /bin/dash", "dash"),
        ("#!/hint/ksh", "ksh"),
        ("#!/zsh", "zsh"),
        ("#!/bin/busybox sh", "busybox"),
    ] {
        for end in ["", " ", "\n", "\r\necho"] {
            let source = format!("{source}{end}");
            assert_eq!(name("", &source), Some(expected), "{source:?}");
        }
    }
}

#[test]
fn other_shells_have_no_dialect() {
    for (source, shebang) in [
        ("#!/usr/bin/env python2.7\n# set -x", "python2.7"),
        ("#!/usr/bin/fish", "fish"),
        // 名前の分からないものを、Bash とは推測しない。
        ("#!/usr/bin/env /usr/bin/python3", "env"),
        ("#!/usr/bin/env", "env"),
    ] {
        let found = Dialect::of("a.sh", source);
        assert_eq!((found.shebang, found.name), (Some(shebang), None));
    }
}

#[test]
fn directives_win_over_the_shebang_and_the_name() {
    let source = "#!/bin/bash\n\n  # note\n# shellcheck enable=x shell=dash disable=SC1000\n";
    let found = Dialect::of("a.zsh", source);
    assert_eq!(found.shebang, Some("bash"));
    assert_eq!(found.directive, Some("dash"));
    assert_eq!(found.name, Some("dash"));
    assert_eq!(name("a.zsh", "#!/bin/bash"), Some("bash"));
    assert_eq!(name("a.zsh", ""), Some("zsh"));
    assert_eq!(name("", "#shellcheck shell=fish"), None);
    for ignored in [
        "echo\n# shellcheck shell=dash",
        "# shellcheckshell=dash",
        "# shell=dash",
        "# shellcheck shell=",
    ] {
        assert_eq!(name("", ignored), Some("bash"), "{ignored}");
    }
}
