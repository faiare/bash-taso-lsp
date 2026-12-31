//! `source` などの行き先。

use std::fs;
use std::path::{Path, PathBuf};

use bash_taso_lsp::sourcing::{
    Finder, SourceCommand, Wanted, commands, is_bats, normalized, without_tilde,
};
use bash_taso_lsp::syntax::Tree;

/// 命令の行と、書かれた行き先。
fn wanted_in(source: &str, is_bats: bool) -> Vec<(u32, Option<String>)> {
    let tree = Tree::parse(source);
    let found = commands(&tree, is_bats).into_iter();
    let read = found.map(|SourceCommand { range, wanted, .. }| {
        let path = match wanted {
            Wanted::Path(path) => Some(path.into()),
            Wanted::Dynamic => None,
        };
        (tree.line(range.start), path)
    });
    read.collect()
}

fn paths(source: &str) -> Vec<Option<String>> {
    let found = wanted_in(source, false).into_iter();
    found.map(|(_, path)| path).collect()
}

fn path(path: &str) -> Option<String> {
    Some(path.into())
}

#[test]
fn literal_paths_are_read() {
    for (source, expected) in [
        ("source file-in-path.sh # x", "file-in-path.sh"),
        ("source '/bin/extension.inc'", "/bin/extension.inc"),
        ("source ./x a b c", "./x"),
        (". ../scripts/release.sh", "../scripts/release.sh"),
        ("source ~/myscript", "~/myscript"),
        ("source \"./a b.sh\"", "./a b.sh"),
        ("source ./a\"b\"'c'.sh", "./abc.sh"),
        ("f() { source ./a.sh; }", "./a.sh"),
        ("if [[ -z $a ]]; then source ./a.sh; fi", "./a.sh"),
        ("source ./a.sh && echo", "./a.sh"),
    ] {
        assert_eq!(paths(source), [path(expected)], "{source}");
    }
    for source in [
        "",
        "source",
        "# source ./a.sh",
        "echo source ./a.sh",
        "load ./a.sh",
        "cat <<END\nsource ./a.sh\nEND",
        "python -c '\nsource ./a.sh\n'",
    ] {
        assert_eq!(paths(source), [], "{source}");
    }
}

/// 初めの展開だけを、いまのディレクトリとみなす。
#[test]
fn a_leading_directory_may_be_dynamic() {
    for argument in [
        "\"${DIR}/libs/lib.sh\"",
        "\"$DIR/libs/lib.sh\"",
        "\"${DIR}/libs\"/lib.sh",
        "\"$DIR\"/libs/lib.sh",
        "$DIR/libs/lib.sh",
        "${DIR}/libs/'lib.sh'",
    ] {
        let found = paths(&format!("source {argument}"));
        assert_eq!(found, [path("./libs/lib.sh")], "{argument}");
    }
    for argument in [
        "\"$DIR\"",
        "$DIR",
        "\"$1.sh\"",
        "\"${DIR}/${OTHER}/lib.sh\"",
        "\"${DIR}/libs\"/$OTHER",
        "\"prefix${DIR}/libs/lib.sh\"",
        "\"$(pwd)/libs/lib.sh\"",
        "\"$DIR\"lib.sh",
        "a/$DIR/lib.sh",
    ] {
        assert_eq!(paths(&format!("source {argument}")), [None], "{argument}");
    }
}

#[test]
fn directives_above_the_command_decide_the_path() {
    let with = |directive: &str, command: &str| paths(&format!("# {directive}\n{command}\n"));
    for command in [
        "source \"$x\"",
        "source \"$x/a.sh\" || exit 1",
        ". \"$x/a.sh\" && echo loaded",
        "source \"$x/a.sh\" && echo loaded || exit 1",
    ] {
        let found = with("shellcheck source=./lib.sh", command);
        assert_eq!(found, [path("./lib.sh")], "{command}");
        for ignored in [
            "source=/dev/null",
            "disable=SC1091",
            "disable=SC1000-SC1100",
        ] {
            let found = with(&format!("shellcheck {ignored}"), command);
            assert_eq!(found, [], "{ignored}: {command}");
        }
    }
    let folder = "shellcheck source-path=testing/files";
    assert_eq!(with(folder, "source a.sh"), [path("testing/files/a.sh")]);
    assert_eq!(with(folder, "source \"$x\""), [None]);
    let own = "shellcheck source-path=SCRIPTDIR";
    assert_eq!(with(own, "source a.sh"), [path("a.sh")]);
    assert_eq!(with("shellcheck disable=SC1090", "source $x"), [None]);

    // 初めの命令だけに効く。
    let found = with(
        "shellcheck source=./a.sh",
        "source \"$x\" && source ./b.sh\nsource ./c.sh",
    );
    assert_eq!(found, [path("./a.sh"), path("./b.sh"), path("./c.sh")]);
}

#[test]
fn bats_files_also_load() {
    let source = "load test_helper\nload \"$x\"\nload\nsource ./a.sh\n";
    let expected = [(0, path("test_helper")), (1, None), (3, path("./a.sh"))];
    assert_eq!(wanted_in(source, true), expected);
    assert_eq!(wanted_in(source, false), [(3, path("./a.sh"))]);
    assert!(is_bats(Path::new("/a/b.bats")));
    assert!(!is_bats(Path::new("/a/bats")) && !is_bats(Path::new("/a/b.bash")));
}

fn project(name: &str, files: &[&str]) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("sourcing")
        .join(name);
    fs::remove_dir_all(&root).ok();
    for file in files {
        let path = root.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "").unwrap();
    }
    root
}

#[test]
fn targets_are_found_from_the_file_and_then_the_folder() {
    let root = project(
        "find",
        &[
            "a.sh",
            "sub/a.sh",
            "only.sh",
            "sub/library #? %23 é.inc",
            "dir/x",
        ],
    );
    let file = root.join("sub/main.sh");
    let find = |finder: &Finder, written: &str| {
        let found = finder.find(&Wanted::Path(written.into()));
        found.map(|path| path.strip_prefix(&root).unwrap().to_owned())
    };
    let finder = Finder::new(&file, Some(&root));
    let found = |written: &str| find(&finder, written);
    assert_eq!(found("a.sh"), Some("sub/a.sh".into()));
    assert_eq!(found("./only.sh"), Some("only.sh".into()));
    assert_eq!(found("../sub/./a.sh"), Some("sub/a.sh".into()));
    let odd = "sub/library #? %23 é.inc";
    assert_eq!(found("library #? %23 é.inc"), Some(odd.into()));
    let absolute = root.join("dir/../a.sh");
    assert_eq!(found(absolute.to_str().unwrap()), Some("a.sh".into()));
    // ディレクトリは読めない。
    for missing in ["none.sh", "dir", "../dir", "", "."] {
        assert_eq!(found(missing), None, "{missing}");
    }
    assert_eq!(finder.find(&Wanted::Dynamic), None);
    assert_eq!(find(&Finder::new(&file, None), "only.sh"), None);
    // 保存していない文書では、作業フォルダーだけから探す。
    let unsaved = Finder::new(Path::new("\0untitled:1"), Some(&root));
    assert_eq!(find(&unsaved, "a.sh"), Some("a.sh".into()));
}

#[test]
fn bats_helpers_are_found_without_their_extension() {
    let root = project("bats", &["test_helper.bash", "both", "both.bash"]);
    let find = |file: &str, written: &str| {
        let file = root.join(file);
        let found = Finder::new(&file, None).find(&Wanted::Path(written.into()));
        found.map(|path| path.file_name().unwrap().to_owned())
    };
    assert_eq!(
        find("a.bats", "test_helper"),
        Some("test_helper.bash".into())
    );
    assert_eq!(
        find("a.bats", "test_helper.bash"),
        Some("test_helper.bash".into())
    );
    assert_eq!(find("a.bats", "both"), Some("both".into()));
    assert_eq!(find("a.sh", "test_helper"), None);
}

#[test]
fn paths_are_normalized_as_written() {
    for (written, expected) in [
        ("/a/./b/../c", "/a/c"),
        ("/../a", "/a"),
        ("a/..", ""),
        ("../../a", "../../a"),
        ("a/../../b", "../b"),
    ] {
        assert_eq!(
            normalized(Path::new(written)),
            Path::new(expected),
            "{written}"
        );
    }
    let home = std::env::home_dir().unwrap();
    assert_eq!(without_tilde("~"), home);
    assert_eq!(without_tilde("~/a//b"), home.join("a/b"));
    for written in ["~user/a", "a/~", "/~/a", ""] {
        assert_eq!(without_tilde(written), Path::new(written));
    }
}
