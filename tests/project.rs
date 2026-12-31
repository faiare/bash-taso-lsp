//! ファイルの収集と、読み直し。

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use bash_taso_lsp::folders::Folders;
use bash_taso_lsp::index::Index;
use bash_taso_lsp::project::{Collector, load, read, reload};
use bash_taso_lsp::settings::Settings;
use bash_taso_lsp::syntax::MAX_SOURCE;
use serde_json::json;

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn project(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("project")
        .join(name);
    fs::remove_dir_all(&root).ok();
    fs::create_dir_all(&root).unwrap();
    for (name, text) in files {
        write(&root.join(name), text);
    }
    root
}

fn collected(root: &Path, settings: &Settings) -> Index {
    load(&Folders::new([root]), settings, &AtomicBool::new(false))
}

/// `root` から見た、索引にあるファイル。
fn files(index: &Index, root: &Path) -> Vec<String> {
    let paths = index.files().map(|(path, _)| {
        let inner = path.strip_prefix(root).unwrap_or(path);
        inner.to_str().unwrap().replace('\\', "/")
    });
    paths.collect()
}

fn names(index: &Index, path: &Path) -> Vec<String> {
    let symbols = index.file(path).unwrap().symbols.iter();
    symbols.map(|one| one.symbol.name.to_string()).collect()
}

/// 知らせを受けて読み直した後の索引。
fn reloaded(index: &Index, root: &Path, settings: &Settings, changed: &[&str]) -> Index {
    let changed: HashSet<PathBuf> = changed.iter().map(|name| root.join(name)).collect();
    let folders = Folders::new([root]);
    let result = reload(index, &folders, settings, &changed, &AtomicBool::new(false));
    let mut index = index.clone();
    for change in result.files {
        index.set(change.path, change.after);
    }
    index
}

fn settings(value: serde_json::Value) -> Settings {
    Settings::default().with(&value).unwrap()
}

#[test]
fn scripts_of_the_folder_are_collected() {
    let root = project(
        "collect",
        &[
            ("a.sh", "a=1"),
            ("sub/b.bash", "b=1"),
            ("sub/c.txt", "c=1"),
            ("python.sh", "#!/usr/bin/env python\nx=1"),
            (".hidden/d.sh", "d=1"),
            ("node_modules/x/e.sh", "e=1"),
            ("sub/node_modules/x/f.sh", "f=1"),
            ("dir.sh/g.inc", "g=1"),
        ],
    );
    let index = collected(&root, &Settings::default());
    assert_eq!(files(&index, &root), ["a.sh", "dir.sh/g.inc", "sub/b.bash"]);
    assert_eq!(names(&index, &root.join("a.sh")), ["a"]);

    let hidden = settings(json!({"globPattern": "{.hidden,sub}/**/*.{sh,bash}"}));
    let index = collected(&root, &hidden);
    assert_eq!(files(&index, &root), [".hidden/d.sh", "sub/b.bash"]);
    let ignored = settings(json!({"backgroundAnalysisIgnore": ["**/sub/**", "a.sh"]}));
    let index = collected(&root, &ignored);
    assert_eq!(
        files(&index, &root),
        ["dir.sh/g.inc", "node_modules/x/e.sh"]
    );
}

#[test]
fn the_number_of_files_is_limited() {
    let root = project("limit", &[("a/x.sh", ""), ("b.sh", ""), ("c.sh", "")]);
    for (limit, expected) in [
        (0, &[][..]),
        (1, &["b.sh"]),
        (2, &["b.sh", "c.sh"]),
        (3, &["a/x.sh", "b.sh", "c.sh"]),
    ] {
        // 浅いものを先に読む。
        let settings = settings(json!({"backgroundAnalysisMaxFiles": limit}));
        assert_eq!(files(&collected(&root, &settings), &root), expected);
    }
}

/// 上限は、後から増えたファイルにも効く。
#[test]
fn files_added_later_are_limited_too() {
    let root = project("limit_later", &[("a.sh", "a=1")]);
    let settings = settings(json!({"backgroundAnalysisMaxFiles": 2}));
    let index = collected(&root, &settings);
    let added = ["b.sh", "c.sh", "d.sh"];
    for name in added {
        write(&root.join(name), "b=1");
    }
    let index = reloaded(&index, &root, &settings, &added);
    assert_eq!(index.files().count(), 2);
    // もう知っているものは、上限に達していても読み直す。
    write(&root.join("a.sh"), "changed=1");
    let index = reloaded(&index, &root, &settings, &["a.sh"]);
    assert_eq!(names(&index, &root.join("a.sh")), ["changed"]);
}

#[test]
fn sourced_files_are_read_wherever_they_are() {
    let root = project(
        "sourced",
        &[
            ("app/a.sh", "source ../lib/b\nsource ./none.sh"),
            ("lib/b", "source ./c.zsh\nb=1"),
            ("lib/c.zsh", "c=1"),
            ("lib/unused.sh", ""),
        ],
    );
    let app = root.join("app");
    let index = collected(&app, &Settings::default());
    assert_eq!(files(&index, &root), ["app/a.sh", "lib/b", "lib/c.zsh"]);
    assert_eq!(index.sourced(&app.join("a.sh")).len(), 2);
    assert!(index.missing().is_empty());
}

#[test]
fn unreadable_files_are_skipped_or_empty() {
    let root = project(
        "unreadable",
        &[("a.sh", "source ./binary.sh; source ./large")],
    );
    fs::write(root.join("binary.sh"), b"a=\xff\xfe").unwrap();
    let large = fs::File::create(root.join("large")).unwrap();
    large.set_len(MAX_SOURCE as u64 + 1).unwrap();
    for name in ["binary.sh", "large", "none", ""] {
        assert_eq!(read(&root.join(name)), None, "{name}");
    }
    // `source` の行き先は、読めなくても、知っているものとして残す。
    let index = collected(&root, &Settings::default());
    assert_eq!(files(&index, &root), ["a.sh", "binary.sh", "large"]);
    assert_eq!(names(&index, &root.join("large")), [""; 0]);
}

#[cfg(unix)]
#[test]
fn links_are_followed_without_going_around() {
    use std::os::unix::fs::symlink;

    let root = project("links", &[("app/a.sh", ""), ("shared/b.sh", "")]);
    let app = root.join("app");
    symlink(root.join("shared"), app.join("one")).unwrap();
    symlink(root.join("shared"), app.join("two")).unwrap();
    symlink(&app, app.join("loop")).unwrap();
    symlink("..", root.join("shared/up")).unwrap();
    symlink("none", app.join("broken.sh")).unwrap();
    let index = collected(&app, &Settings::default());
    let found = files(&index, &app);
    for expected in ["a.sh", "one/b.sh", "two/b.sh"] {
        assert!(found.iter().any(|path| path == expected), "{found:?}");
    }
    assert!(
        !found.iter().any(|path| path.starts_with("loop")),
        "{found:?}"
    );
}

#[test]
fn a_cancelled_collection_ends_early() {
    let root = project("cancelled", &[("a.sh", "")]);
    let cancelled = AtomicBool::new(true);
    let index = load(&Folders::new([&root]), &Settings::default(), &cancelled);
    assert_eq!(index.files().count(), 0);
}

#[test]
fn changed_files_are_read_again() {
    let root = project("reload", &[("a.sh", "a=1"), ("sub/b.sh", "b=1")]);
    let settings = Settings::default();
    let index = collected(&root, &settings);
    write(&root.join("a.sh"), "changed=1");
    write(&root.join("new.sh"), "new=1");
    write(&root.join("other.txt"), "x=1");
    write(&root.join("python.sh"), "#!/usr/bin/python\nx=1");
    write(&root.join("node_modules/x.sh"), "x=1");
    fs::remove_dir_all(root.join("sub")).unwrap();
    let changed = [
        "a.sh",
        "new.sh",
        "other.txt",
        "python.sh",
        "node_modules/x.sh",
        "sub",
    ];
    let index = reloaded(&index, &root, &settings, &changed);
    assert_eq!(files(&index, &root), ["a.sh", "new.sh"]);
    assert_eq!(names(&index, &root.join("a.sh")), ["changed"]);
}

/// 行き先が増えたり消えたりすれば、書き換えていない `source` のつながりも変わる。
#[test]
fn links_follow_files_that_come_and_go() {
    let root = project("targets", &[("a.sh", "source ./lib\n")]);
    let settings = Settings::default();
    let index = collected(&root, &settings);
    let sourced = |index: &Index| {
        let found = index.sourced(&root.join("a.sh"));
        found
            .iter()
            .map(|path| path.to_path_buf())
            .collect::<Vec<_>>()
    };
    assert!(sourced(&index).is_empty());
    write(&root.join("lib"), "lib=1");
    let index = reloaded(&index, &root, &settings, &["lib"]);
    assert_eq!(sourced(&index), [root.join("lib")]);
    assert_eq!(names(&index, &root.join("lib")), ["lib"]);
    fs::remove_file(root.join("lib")).unwrap();
    let index = reloaded(&index, &root, &settings, &["lib"]);
    assert!(sourced(&index).is_empty());
    assert_eq!(files(&index, &root), ["a.sh"]);
}

#[test]
fn only_what_changed_is_returned() {
    let root = project("unchanged", &[("a.sh", "source ./b.sh"), ("b.sh", "")]);
    let settings = Settings::default();
    let index = collected(&root, &settings);
    let folders = Folders::new([&root]);
    let never = AtomicBool::new(false);
    let nothing = HashSet::from([root.join("none.sh")]);
    let result = reload(&index, &folders, &settings, &nothing, &never);
    assert_eq!(result.files.len(), 0);
}

/// 収集と読み直しで、同じファイルを選ぶ。
#[test]
fn collecting_and_watching_agree() {
    let collector = Collector::new(&Settings::default());
    let folders = Folders::new(["/p", "/p/node_modules/own", "/q"]);
    let collects = |path: &str| collector.collects(&folders, Path::new(path));
    for path in [
        "/p/a.sh",
        "/p/x/y/a.inc",
        "/q/a.command",
        "/p/node_modules/own/a.sh",
    ] {
        assert!(collects(path), "{path}");
    }
    for path in [
        "/r/a.sh",
        "/p/a.zsh",
        "/p/.git/hooks/a.sh",
        "/p/.a.sh",
        "/p/.sh",
        "/p/node_modules/x/a.sh",
        "/p",
    ] {
        assert!(!collects(path), "{path}");
    }
}

#[test]
fn folders_may_be_inside_each_other() {
    let folders = Folders::new(["/a", "/a/b", "/a", "/c"]);
    assert_eq!(folders.iter().count(), 3);
    let split = folders.split(Path::new("/a/b/c.sh")).unwrap();
    assert_eq!(split, (Path::new("/a/b"), Path::new("c.sh")));
    assert_eq!(folders.split(Path::new("/ab/c.sh")), None);
    let root = |path: &'static str| folders.root_of(Path::new(path));
    assert_eq!(root("/c/x.sh"), Some(Path::new("/c")));
    assert_eq!(root("/x.sh"), Some(Path::new("/a")));
    assert_eq!(Folders::default().root_of(Path::new("/x.sh")), None);
    let changed = folders.changed(&["/a".into()], &["/c".into(), "/d".into()]);
    assert_eq!(changed, Folders::new(["/a/b", "/c", "/d"]));
}

/// 自分のディレクトリへのリンクがあると、同じファイルを、違うパスで際限なくたどれる。
#[cfg(unix)]
#[test]
fn sourcing_through_a_link_to_itself_ends() {
    use std::os::unix::fs::symlink;
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    let root = project(
        "links-sourced",
        &[
            ("x.sh", ". a/x.sh\n. b/x.sh\n. a/lib/y.sh\n"),
            ("lib/y.sh", "y=1\n"),
        ],
    );
    for name in ["a", "b", "lib/up"] {
        let target = if name == "lib/up" { ".." } else { "." };
        symlink(target, root.join(name)).unwrap();
    }
    let cancelled = AtomicBool::new(false);
    let index = std::thread::scope(|scope| {
        let loading =
            scope.spawn(|| load(&Folders::new([&root]), &Settings::default(), &cancelled));
        for _ in 0..500 {
            if loading.is_finished() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        cancelled.store(true, Ordering::Relaxed);
        loading.join().unwrap()
    });
    assert_eq!(files(&index, &root), ["lib/y.sh", "x.sh"]);
}

#[test]
fn a_long_chain_of_sourced_files_is_read_quickly() {
    let count = 3000;
    let links = (0..count).map(|at| (format!("{at}.txt"), format!(". ./{}.txt\n", at + 1)));
    let links: Vec<_> = links.collect();
    let mut files: Vec<(&str, &str)> = links.iter().map(|(a, b)| (&**a, &**b)).collect();
    files.push(("a.sh", ". ./0.txt\n"));
    let root = project("chain", &files);
    let start = std::time::Instant::now();
    let index = collected(&root, &Settings::default());
    let elapsed = start.elapsed();
    assert_eq!(index.files().count(), count + 1);
    assert!(elapsed < std::time::Duration::from_secs(2), "{elapsed:?}");
}
