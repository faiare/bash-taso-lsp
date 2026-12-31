//! 宣言の要約と、`source` によるつながり。

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bash_taso_lsp::index::{Index, Summary};
use bash_taso_lsp::sourcing::{SourceCommand, Wanted};
use bash_taso_lsp::syntax::Tree;
use bash_taso_lsp::text::TextRange;

/// `links` は、ファイルと、それが `source` するもの。
fn index(links: &[(&str, &[&str])]) -> Index {
    Index::new(links.iter().map(|(name, targets)| {
        let sources = targets.iter().map(|target| SourceCommand {
            range: TextRange::default(),
            wanted: Wanted::Path((*target).into()),
            target: Some(Path::new(target).into()),
        });
        let summary = Summary {
            symbols: Arc::default(),
            sources: sources.collect(),
        };
        (Arc::from(Path::new(name)), Arc::new(summary))
    }))
}

fn names(paths: &[Arc<Path>]) -> Vec<&str> {
    paths.iter().map(|path| path.to_str().unwrap()).collect()
}

fn sorted(paths: &[Arc<Path>]) -> Vec<&str> {
    let mut names = names(paths);
    names.sort_unstable();
    names
}

#[test]
fn a_summary_holds_declarations_with_their_comments() {
    let source = "\
# first
#
#  second
a=1

b=2 # not above
# shown
f() { :; }
source ./x.sh
";
    let summary = Summary::new(&Tree::parse(source), Path::new("/a.sh"));
    let symbols = summary.symbols.iter();
    let found: Vec<_> = symbols
        .map(|declared| (&*declared.symbol.name, declared.comment.as_deref()))
        .collect();
    let expected = [
        ("a", Some("first\n\n second")),
        ("b", None),
        ("f", Some("shown")),
    ];
    assert_eq!(found, expected);
    assert_eq!(summary.sources.len(), 1);
    assert_eq!(summary.sources[0].target, None);
}

#[test]
fn sourced_files_are_followed_once() {
    let index = index(&[
        ("a", &["b", "c", "b"]),
        ("b", &["d"]),
        ("c", &["d", "a"]),
        ("d", &["missing"]),
        ("e", &["a"]),
    ]);
    let sourced = |path: &str| {
        let found = index.sourced(Path::new(path));
        names(&found).join(" ")
    };
    // `c` が `a` を読むので、`a` 自身も含む。
    assert_eq!(sourced("a"), "b d missing c a");
    assert_eq!(sourced("d"), "missing");
    assert_eq!(sourced("missing"), "");
    let missing: Vec<_> = index.missing().into_iter().collect();
    assert_eq!(names(&missing), ["missing"]);
}

#[test]
fn reachable_files_start_with_the_asked_one() {
    let index = index(&[("a", &["b"]), ("b", &["a"]), ("c", &[])]);
    let reachable = |path: &str, everything| {
        let found = index.reachable(Path::new(path), everything);
        names(&found).join(" ")
    };
    assert_eq!(reachable("a", false), "a b");
    assert_eq!(reachable("c", false), "c");
    assert_eq!(reachable("c", true), "c a b");
    assert_eq!(reachable("unknown", true), "unknown a b c");
}

/// `source` される側が、必ず先に並ぶ。
#[test]
fn original_declarations_are_looked_for_from_the_bottom() {
    let index = index(&[
        ("main", &["one", "two"]),
        ("one", &["base"]),
        ("two", &["one"]),
        ("base", &[]),
        ("other", &["main"]),
    ]);
    let ordered = |path: &str, everything| {
        let found = index.reachable_in_order(Path::new(path), everything);
        names(&found).join(" ")
    };
    assert_eq!(ordered("main", false), "base one two main");
    assert_eq!(ordered("main", true), "base one two main other");
    assert_eq!(ordered("base", false), "base");
}

#[test]
fn cycles_do_not_repeat_files() {
    let index = index(&[("a", &["b", "a"]), ("b", &["c"]), ("c", &["b", "a"])]);
    for path in ["a", "b", "c"] {
        let ordered = index.reachable_in_order(Path::new(path), false);
        assert_eq!(sorted(&ordered), ["a", "b", "c"]);
        assert_eq!(names(&ordered).last(), Some(&path));
        let linked = index.linked(Path::new(path), false);
        assert_eq!(linked.len(), 2, "{path}");
        assert!(!names(&linked).contains(&path));
    }
}

#[test]
fn linked_files_are_those_that_source_it() {
    let index = index(&[
        ("a", &["b"]),
        ("b", &["c"]),
        ("c", &[]),
        ("d", &["a"]),
        ("e", &[]),
    ]);
    let linked = |path: &str, everything| {
        let found = index.linked(Path::new(path), everything);
        sorted(&found).join(" ")
    };
    assert_eq!(linked("c", false), "a b d");
    assert_eq!(linked("d", false), "");
    assert_eq!(linked("e", true), "a b c d");
}

#[test]
fn setting_a_file_tells_whether_it_changed() {
    let mut index = Index::default();
    let path: Arc<Path> = Path::new("/a.sh").into();
    let summary = |source: &str| Some(Arc::new(Summary::new(&Tree::parse(source), &path)));
    assert!(index.set(path.clone(), summary("a=1")));
    assert!(!index.set(path.clone(), summary("a=1")));
    assert!(!index.set(path.clone(), summary("a=1 # x")));
    assert!(index.set(path.clone(), summary("\na=1")));
    assert!(index.file(&path).is_some() && index.files().count() == 1);
    assert!(index.set(path.clone(), None));
    assert!(!index.set(path.clone(), None));
}

/// 多くのファイルが長くつながっていても、待たせない。
#[test]
fn long_chains_are_followed_quickly() {
    let names: Vec<String> = (0..2_000).map(|at| format!("{at:05}")).collect();
    let links: Vec<(&str, Vec<&str>)> = names
        .iter()
        .enumerate()
        .map(|(at, name)| {
            let next = names[at + 1..].iter().take(3).map(String::as_str);
            (name.as_str(), next.collect())
        })
        .collect();
    let links: Vec<(&str, &[&str])> = links
        .iter()
        .map(|(name, next)| (*name, next.as_slice()))
        .collect();
    let index = index(&links);
    let start = Instant::now();
    let first = Path::new(&names[0]);
    assert_eq!(index.sourced(first).len(), 1_999);
    let ordered = index.reachable_in_order(first, false);
    assert!(ordered.is_sorted_by(|one, next| one > next));
    let last = Path::new(names.last().unwrap());
    assert_eq!(index.linked(last, false).len(), 1_999);
    let elapsed = start.elapsed();
    assert!(elapsed < Duration::from_secs(5), "{elapsed:?}");
}

/// 編集のたびに要約するので、宣言や `source` が多くても、2 乗の時間をかけない。
#[test]
fn large_files_are_summarized_quickly() {
    let comments = "# a long license\n".repeat(20_000);
    let on_one_line: String = (0..20_000).map(|at| format!("a{at}=1;")).collect();
    let sources: String = (0..20_000)
        .map(|at| format!("source ./{at}.sh\n"))
        .collect();
    let path = Path::new("/none/a.sh");
    let folders = Default::default();
    let start = Instant::now();
    for source in [comments + &on_one_line, sources] {
        let tree = Tree::parse(source);
        let before = Summary::new(&tree, path).resolved(path, &folders, None);
        let after = Summary::new(&tree, path).resolved(path, &folders, Some(&before));
        assert_eq!(before, after);
    }
    let elapsed = start.elapsed();
    assert!(elapsed < Duration::from_secs(5), "{elapsed:?}");
}

/// 複数行の文字列の中では、`#` で始まる行も宣言になる。前の行のすべてを、行ごとに写さない。
#[test]
fn comments_do_not_pile_up() {
    let lines = (0..5000).map(|at| format!("# $(a{at}=1)\n"));
    let source = format!("x=\"\n{}\"\n", lines.collect::<String>());
    let summary = Summary::new(&Tree::parse(&*source), Path::new("/a.sh"));
    assert_eq!(summary.symbols.len(), 5001);
    let comments = summary.symbols.iter();
    let comments = comments.filter_map(|declared| declared.comment.as_deref());
    assert!(comments.map(str::len).sum::<usize>() <= source.len());
}
