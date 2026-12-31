//! ShellCheck のディレクティブ。

use bash_taso_lsp::directive::{Directive, disables, parse};

fn read(comment: &str) -> Vec<Directive<'_>> {
    parse(comment).collect()
}

#[test]
fn directives_are_read_from_a_comment() {
    for (comment, expected) in [
        ("# shellcheck disable=SC1000", Directive::Disable("SC1000")),
        (
            "#shellcheck disable=SC1000,SC2000-SC2002 # a comment",
            Directive::Disable("SC1000,SC2000-SC2002"),
        ),
        ("# shellcheck disable=all", Directive::Disable("all")),
        ("# shellcheck source=foo.sh", Directive::Source("foo.sh")),
        (
            "# shellcheck source=/dev/null # a comment",
            Directive::Source("/dev/null"),
        ),
        (
            "#  shellcheck\tsource-path=SCRIPTDIR",
            Directive::SourcePath("SCRIPTDIR"),
        ),
    ] {
        assert_eq!(read(comment), [expected], "{comment}");
    }
    let several = "# shellcheck cats=dogs disable=SC1 enable=\"foo\" source=a source-path=b";
    assert_eq!(
        read(several),
        [
            Directive::Disable("SC1"),
            Directive::Source("a"),
            Directive::SourcePath("b")
        ]
    );
}

#[test]
fn other_comments_have_no_directives() {
    for comment in [
        "# foo bar",
        "# shellcheck",
        "# shellcheck disable = ",
        "# shellcheck source=",
        "# shellcheckdisable=SC1000",
        "shellcheck disable=SC1000",
        "# # shellcheck disable=SC1000",
        "",
    ] {
        assert_eq!(read(comment), [], "{comment}");
    }
}

#[test]
fn rules_are_disabled_by_number_or_range() {
    for (rules, code, expected) in [
        ("SC1091", 1091, true),
        ("SC1000,SC1091", 1091, true),
        ("SC1000-SC1100", 1091, true),
        ("SC1091-SC1091", 1091, true),
        ("SC1000-SC1090", 1091, false),
        ("SC1100-SC1000", 1091, false),
        ("SC0-SC-1", 0, false),
        ("SC10910", 1091, false),
        ("SC1-SC99999999999999", 1091, false),
        ("", 0, false),
        (",", 0, false),
    ] {
        assert_eq!(disables(rules, code), expected, "{rules}");
    }
}
