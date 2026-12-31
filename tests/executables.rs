//! `PATH` のコマンド。

#![cfg(unix)]

use std::env;
use std::fs;
use std::os::unix::fs::{PermissionsExt as _, symlink};
use std::path::{Path, PathBuf};

use bash_taso_lsp::external::executables::Executables;

fn write(path: &Path, mode: u32) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, "#!/bin/sh\n").unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

fn root(name: &str) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("executables")
        .join(name);
    fs::remove_dir_all(&root).ok();
    fs::create_dir_all(&root).unwrap();
    root
}

fn names(path: &[&Path]) -> Vec<String> {
    let path = env::join_paths(path).unwrap();
    let found = Executables::from_path(&path);
    found.names().iter().cloned().collect()
}

#[test]
fn commands_are_the_executable_files_directly_in_the_path() {
    let root = root("direct");
    write(&root.join("a/command"), 0o755);
    write(&root.join("a/plain"), 0o644);
    write(&root.join("a/sub/inner"), 0o755);
    write(&root.join("b/other"), 0o755);
    write(&root.join("b/command"), 0o755);
    let missing = root.join("none");
    let found = names(&[&root.join("a"), &missing, &root.join("b")]);
    assert_eq!(found, ["command", "other"]);
    // コマンドそのものを書いてもよい。
    assert_eq!(names(&[&root.join("a/command")]), ["command"]);
    assert_eq!(names(&[&root.join("a/plain")]), [""; 0]);
}

#[test]
fn links_are_followed_and_keep_their_names() {
    let root = root("links");
    let bin = root.join("bin");
    write(&bin.join("command"), 0o755);
    write(&root.join("plain"), 0o644);
    for (target, link) in [
        ("command", "alias"),
        ("alias", "another-alias"),
        ("../plain", "plain"),
        ("missing", "broken"),
        ("cycle", "cycle"),
        ("../bin", "directory"),
    ] {
        symlink(target, bin.join(link)).unwrap();
    }
    let expected = ["alias", "another-alias", "command"];
    assert_eq!(names(&[&bin]), expected);
    symlink(&bin, root.join("linked")).unwrap();
    assert_eq!(names(&[&root.join("linked")]), expected);
}

#[test]
fn commands_are_known_by_name_or_absolute_path() {
    let root = root("contains");
    write(&root.join("command"), 0o755);
    write(&root.join("plain"), 0o644);
    let executables = Executables::from_path(root.as_os_str());
    let contains = |command: &str| executables.contains(command);
    assert!(contains("command"));
    assert!(!contains("plain") && !contains("ls") && !contains("./command") && !contains(""));
    let absolute = |name: &str| contains(root.join(name).to_str().unwrap());
    assert!(absolute("command"));
    assert!(!absolute("plain") && !absolute("none"));
    assert!(!contains(root.to_str().unwrap()), "ディレクトリ");
}

/// 実行できるのは、サーバーを動かしている利用者から見て許されたものだけ。
#[test]
fn permissions_are_those_of_the_user() {
    let root = root("permissions");
    write(&root.join("others-only"), 0o645);
    // root は、誰かが実行できるファイルなら、どれも実行できる。
    if rustix::process::geteuid().is_root() {
        return;
    }
    let executables = Executables::from_path(root.as_os_str());
    assert!(!executables.contains(root.join("others-only").to_str().unwrap()));
    assert!(!executables.contains("others-only"));
}
