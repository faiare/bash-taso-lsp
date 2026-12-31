//! ファイルの glob。期待は、本家の使う fast-glob（picomatch）の動き。

use std::time::{Duration, Instant};

use bash_taso_lsp::glob::Glob;

fn check(pattern: &str, matching: &[&str], others: &[&str]) {
    let glob = Glob::new(pattern, false);
    for path in matching {
        assert!(glob.matches(path), "{pattern} は {path} に当たる");
    }
    for path in others {
        assert!(!glob.matches(path), "{pattern} は {path} に当たらない");
    }
}

#[test]
fn the_default_pattern_finds_scripts_at_any_depth() {
    check(
        "**/*@(.sh|.inc|.bash|.command)",
        &["a.sh", "a/b/c.inc", "a.b.bash", "日本/語.command"],
        &[
            "a.zsh",
            "a.sh/b",
            "a.shx",
            ".a.sh",
            ".git/a.sh",
            "a/.b/c.sh",
            ".sh",
            "sh",
            "",
        ],
    );
}

#[test]
fn stars_do_not_cross_directories() {
    check("*.sh", &["a.sh"], &["a/b.sh", ".a.sh", ".sh"]);
    check("a/*/c", &["a/b/c"], &["a/c", "a/b/b/c", "a/.b/c"]);
    check("a?c", &["abc", "aあc"], &["ac", "a/c", "abbc"]);
    check("./a*", &["a", "ab"], &["b"]);
}

#[test]
fn double_stars_cross_directories() {
    check("**", &["a", "a/b/c.sh"], &[".a", "a/.b"]);
    check("a/**", &["a/b", "a/b/c"], &["b/a", "a/.b"]);
    check("**/a", &["a", "b/a", "b/c/a"], &["ba", "a/b"]);
    check("a/**/b", &["a/b", "a/x/b", "a/x/y/b"], &["ab", "a/xb"]);
    // 名前の一部では、`*` と同じ。
    check("a**b", &["ab", "axxb"], &["a/b"]);
}

#[test]
fn groups_and_classes_choose_between_parts() {
    check(
        "*.{sh,bash}",
        &["a.sh", "a.bash"],
        &["a.zsh", "a.{sh,bash}"],
    );
    check("{a,b{c,d}}/x", &["a/x", "bc/x", "bd/x"], &["b/x"]);
    check(
        "{.cache,visible}/**/*.sh",
        &[".cache/n/a.sh", "visible/a.sh"],
        &["a.sh"],
    );
    check("{a}", &["{a}"], &["a"]);
    check("[a-c][!x]", &["ay", "bz"], &["ax", "dy", "a/"]);
    check("[^a]", &["b"], &["a", "/"]);
    check("[]a]", &["]", "a"], &["b"]);
    check("a?(b)c", &["ac", "abc"], &["abbc"]);
    check("a*(b|c)d", &["ad", "abcbd"], &["axd"]);
    check("a+(b)", &["ab", "abb"], &["a"]);
    check(
        "!(a|b).sh",
        &["c.sh", "ab.sh"],
        &["a.sh", "b.sh", "c/d.sh", ".c.sh"],
    );
    check(r"\*a", &["*a"], &["ba"]);
}

/// 閉じていないものは、文字として読む。
#[test]
fn unclosed_parts_are_literal() {
    check("[a", &["[a"], &["a"]);
    check("{a,b", &["{a,b"], &["a"]);
    check("@(a", &["@(a"], &["a"]);
    check("a\\", &["a\\"], &["a"]);
}

#[test]
fn hidden_names_match_when_asked() {
    let glob = Glob::new("**/.git/**", true);
    assert!(glob.matches(".git/config") && glob.matches("a/.git/b/.c"));
    assert!(!glob.matches(".github/a"));
    let glob = Glob::new("**/build/**", true);
    assert!(glob.matches(".a/build/x"));
    assert!(Glob::new("*", true).matches(".a"));
}

/// どう書いても、終わらなくならない。
#[test]
fn hostile_patterns_finish() {
    let start = Instant::now();
    let path = "a".repeat(300);
    for pattern in [
        "*a".repeat(100) + "b",
        "+(+(+(a|aa)|a)|a)b".to_owned(),
        "*(*(*(*(a))))b".to_owned(),
        "!(!(!(!(a*)*)*)*)b".to_owned(),
        "{".repeat(10_000),
        "{".repeat(40) + "a" + &"}".repeat(40),
        "{a,".repeat(40) + &"{".repeat(40) + &"}".repeat(80),
        "@(".repeat(10_000),
        "[".repeat(10_000),
        "{a,".repeat(2_000) + &"}".repeat(2_000),
    ] {
        let _ = Glob::new(&pattern, false).matches(&path);
    }
    let elapsed = start.elapsed();
    assert!(elapsed < Duration::from_secs(5), "{elapsed:?}");
}
