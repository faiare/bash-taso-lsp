//! 悪意のあるリポジトリや、壊れた大きなファイルを開いても、止まらず、メモリを使い尽くさないこと。
//!
//! 時間の上限は、長さの 2 乗の計算を見つけるためのもので、速さの目標ではない。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use bash_taso_lsp::declarations;
use bash_taso_lsp::folders::Folders;
use bash_taso_lsp::index::{Index, Summary};
use bash_taso_lsp::origin::{symbol_at, word_at};
use bash_taso_lsp::project;
use bash_taso_lsp::settings::Settings;
use bash_taso_lsp::sourcing::normalized;
use bash_taso_lsp::syntax::{MAX_SOURCE, Tree};
use serde_json::{Value, json};

use client::{Client, at, uri};

#[allow(dead_code, reason = "一部の項目だけを使う")]
mod client;

const LIMIT: Duration = Duration::from_secs(5);

/// `line` の `#` を番号にして、`count` 回書いたもの。
fn many(line: &str, count: usize) -> String {
    (0..count)
        .map(|at| line.replace('#', &at.to_string()))
        .collect()
}

/// `open` と `close` で、`count` 重に囲んだもの。
fn nested(open: &str, close: &str, count: usize) -> String {
    format!("{}{}", many(open, count), close.repeat(count))
}

fn within<T>(name: &str, work: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let found = work();
    let spent = start.elapsed();
    assert!(spent < LIMIT, "{name}: {spent:?}");
    found
}

/// 1 つのファイルについて、機能の使うものをすべて求める。
fn examine(source: &str) -> Tree {
    let name: String = source.chars().take(40).collect();
    let tree = within(&format!("parse {name:?}"), || Tree::parse(source));
    let end = u32::try_from(source.len()).unwrap();
    within(&format!("summary {name:?}"), || {
        Summary::new(&tree, Path::new("/p/a.bats"))
    });
    within(&format!("all {name:?}"), || declarations::all(&tree));
    for offset in [0, end / 2, end.saturating_sub(1), end] {
        within(&format!("visible {offset} {name:?}"), || {
            let word = word_at(&tree, offset).map(str::len);
            let symbol = symbol_at(&tree, offset).map(|symbol| symbol.range);
            (declarations::visible(&tree, offset), word, symbol)
        });
    }
    tree
}

/// `files` だけのディレクトリ。
fn written(name: &str, files: &[(String, String)]) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("extreme");
    let root = root.join(name);
    fs::remove_dir_all(&root).ok();
    fs::create_dir_all(&root).unwrap();
    for (name, text) in files {
        client::write_file(&root.join(name), text);
    }
    root
}

fn load(root: &Path, settings: &Settings) -> Index {
    let folders = Folders::new([root]);
    within("load", || {
        project::load(&folders, settings, &AtomicBool::new(false))
    })
}

/// ファイルの数の上限を外したもの。
fn unlimited() -> Settings {
    Settings {
        background_analysis_max_files: usize::MAX,
        ..Settings::default()
    }
}

#[test]
fn deeply_nested_code_is_read_quickly() {
    for (open, close) in [
        ("(a#=1; ", ")"),
        ("{ a#=1; ", "}\n"),
        ("$(a#=1; ", ")"),
        ("f#() {\nlocal a#=1\nb#=1\n", "}\n"),
        ("if a; then b#=1\n", "fi\n"),
        ("\"${a#:-", "}\""),
        ("\"$(b#=1 ", ")\""),
        ("$((", "))"),
        ("[[ ( a#", " ) ]]"),
        ("while read -r a#; do\n", "done\n"),
        ("case a in b#)\n", "esac\n"),
        ("a#=1 && ", ""),
        ("read a# | ", ""),
        ("! ", ""),
    ] {
        examine(&nested(open, close, 3000));
        // 閉じていないもの。
        examine(&many(open, 3000));
    }
}

#[test]
fn long_files_are_read_quickly() {
    for line in [
        "a#=1\n",
        "a=#\n",
        "f#() { local a=1; b=2; }\n",
        "f() { a#=1; }\n",
        "read -r a# b# < c\n",
        ": \"${a#:=1}\"\n",
        "# a#\n",
        "source ./a#.sh\n",
        "a && # shellcheck source=b\n. \"$c/#\"\n",
        "echo $a# ${b#} \"$c\"\n",
    ] {
        examine(&many(line, 20_000));
    }
}

#[test]
fn long_lines_are_read_quickly() {
    for source in [
        format!("echo {}", many("a# ", 50_000)),
        format!("a=({})", many("[#]=b ", 20_000)),
        format!("a={}", "b".repeat(1_000_000)),
        format!("a=\"{}\"", "$b".repeat(50_000)),
        format!("read {}", many("a# ", 20_000)),
        format!("local {}", many("a#=1 ", 20_000)),
        format!("f() {{ local {}; }}", many("a#=1 ", 20_000)),
        many("a#=1;", 20_000),
        // 開いたまま終わるパイプラインは、tree-sitter が末尾で 2 乗の計算をするので、短くする。
        many("a# | ", 3000),
        format!("{}b\n", many("a# | ", 20_000)),
        many("a# && ", 20_000),
        format!("# {}", "あ😀".repeat(100_000)),
        format!("# shellcheck disable={}\n. a", many("SC#,", 50_000)),
        format!("source \"$a{}\"", "/b".repeat(100_000)),
        format!("source $a{}", "\"/b\"".repeat(20_000)),
    ] {
        examine(&source);
    }
}

#[test]
fn broken_code_is_read_quickly() {
    for piece in [
        "(",
        ")",
        "{ ",
        "}",
        "$(",
        "${",
        "\"",
        "'",
        "`",
        "[[ ",
        "((",
        "if ",
        "fi\n",
        "case ",
        ";;\n",
        "do\n",
        "<<A\n",
        "<<-'A'\n",
        "f() ",
        "|",
        "&",
        ">",
        "\\",
        "\0",
        "\r",
        "\u{feff}",
        "$",
        "a=(",
        "function ",
        "for a in ",
        "$'",
        "<(",
        "esac\n",
        "a[",
        "?",
        "é",
        "😀",
    ] {
        examine(&piece.repeat(5000));
    }
}

/// 大きすぎるファイルは、何もないものとして扱う。
#[test]
fn huge_files_are_not_parsed() {
    let line = "a=1\n";
    let largest = line.repeat(MAX_SOURCE / line.len());
    let tree = Tree::parse(&*format!("{largest}#"));
    assert!(!tree.is_complete());
    assert!(declarations::all(&tree).is_empty());

    let root = written(
        "huge",
        &[
            ("a.sh".into(), format!("{largest}#")),
            ("b.sh".into(), "source a.sh\nb=1\n".into()),
        ],
    );
    assert_eq!(project::read(&root.join("a.sh")), None);
    let index = load(&root, &Settings::default());
    assert_eq!(index.sourced(&root.join("b.sh")).len(), 1);
}

/// 索引のすべての尋ね方。
fn ask(index: &Index, path: &Path) -> usize {
    let found = within("sourced", || index.sourced(path));
    for everything in [false, true] {
        within("reachable", || index.reachable(path, everything));
        within("in order", || index.reachable_in_order(path, everything));
        within("linked", || index.linked(path, everything));
    }
    found.len()
}

fn sourcing(name: &str, count: usize, text: impl Fn(usize) -> String) -> (Index, PathBuf) {
    let files = (0..count).map(|at| (format!("s{at}.sh"), text(at)));
    let root = written(name, &files.collect::<Vec<_>>());
    let index = load(&root, &unlimited());
    (index, root)
}

#[test]
fn many_files_that_source_each_other_are_followed_quickly() {
    const COUNT: usize = 1000;
    // 1 本につながったもの。
    let (index, root) = sourcing("chain", COUNT, |at| format!("source ./s{}.sh\n", at + 1));
    assert_eq!(ask(&index, &root.join("s0.sh")), COUNT - 1);
    ask(&index, &root.join(format!("s{}.sh", COUNT - 1)));

    // 輪。
    let (index, root) = sourcing("ring", COUNT, |at| {
        format!("source ./s{}.sh\n", (at + 1) % COUNT)
    });
    assert_eq!(ask(&index, &root.join("s0.sh")), COUNT);

    // 1 つが、すべてを読み込むもの。
    let (index, root) = sourcing("star", COUNT, |at| match at {
        0 => many("source ./s#.sh\n", COUNT),
        _ => "a=1\n".into(),
    });
    assert_eq!(ask(&index, &root.join("s0.sh")), COUNT);
    ask(&index, &root.join("s1.sh"));
}

/// どれもが、すべてを読み込む。
#[test]
fn files_that_all_source_each_other_are_followed_quickly() {
    let (index, root) = sourcing("mesh", 150, |_| many("source ./s#.sh\n", 150));
    assert_eq!(ask(&index, &root.join("s0.sh")), 150);
}

/// 裏で読む数の上限の外でも、`source` されるものは読む。
#[test]
fn long_chains_are_read_beyond_the_limit_of_files() {
    let files = (0..300).map(|at| (format!("s{at:03}"), format!(". ./s{:03}\n", at + 1)));
    let mut files: Vec<_> = files.collect();
    files.push(("a.sh".into(), "source s000\n".into()));
    let root = written("beyond", &files);
    let index = load(&root, &Settings::default());
    assert_eq!(index.sourced(&root.join("a.sh")).len(), 300);
}

#[test]
fn long_paths_are_normalized_quickly() {
    let path = format!("/{}a", "b/../".repeat(100_000));
    assert_eq!(
        within("normalized", || normalized(Path::new(&path))),
        Path::new("/a")
    );
    let path = "../".repeat(100_000);
    within("normalized", || normalized(Path::new(&path)));
}

/// UTF-8 でないものや、空・BOM・NUL のあるもの。ほかのファイルを隠さない。
#[test]
fn strange_contents_do_not_hide_the_other_files() {
    let root = written("contents", &[]);
    for (name, source) in [
        ("bom.sh", &b"\xef\xbb\xbfbom=1\n"[..]),
        ("crlf.sh", b"crlf=1\r\nif a; then\r\n  b\r\nfi\r\n"),
        ("cr.sh", b"cr=1\rb=1\r"),
        ("empty.sh", b""),
        ("latin.sh", b"# caf\xe9\nlatin=1\n"),
        ("nul.sh", b"\0\0\nnul=1\n"),
        ("utf16.sh", b"\xff\xfea\0=\x001\0\n\0"),
        ("fine.sh", b"source ./latin.sh\nfine=1\n"),
    ] {
        fs::write(root.join(name), source).unwrap();
    }
    let index = load(&root, &Settings::default());
    let has = |name: &str| {
        let summary = index.file(&root.join(format!("{name}.sh")));
        summary.is_some_and(|summary| {
            let mut symbols = summary.symbols.iter();
            symbols.any(|declared| &*declared.symbol.name == name)
        })
    };
    for name in ["crlf", "cr", "nul", "fine"] {
        assert!(has(name), "{name}");
    }
    assert!(!has("latin") && !has("utf16"));
    assert_eq!(project::read(&root.join("latin.sh")), None);
}

#[cfg(unix)]
mod special {
    use std::os::unix::fs::{PermissionsExt as _, symlink};
    use std::process::Command;
    use std::sync::mpsc::channel;

    use super::*;

    fn make_pipe(path: &Path) {
        let made = Command::new("mkfifo").arg(path).status().unwrap();
        assert!(made.success());
    }

    /// 名前付きパイプは、開くと、書く相手が現れるまで返らない。
    #[test]
    fn pipes_are_not_opened() {
        let root = written(
            "pipes",
            &[("a.sh".into(), "source ./pipe.sh\n. ./link.sh\na=1\n".into())],
        );
        make_pipe(&root.join("pipe.sh"));
        symlink(root.join("pipe.sh"), root.join("link.sh")).unwrap();
        let (sender, receiver) = channel();
        let path = root.clone();
        std::thread::spawn(move || {
            let read = project::read(&path.join("pipe.sh"));
            let index = project::load(
                &Folders::new([&path]),
                &Settings::default(),
                &AtomicBool::new(false),
            );
            sender
                .send((read, index.sourced(&path.join("a.sh"))))
                .unwrap();
        });
        assert_eq!(receiver.recv_timeout(LIMIT), Ok((None, Vec::new())));
    }

    #[test]
    fn links_and_unreadable_places_do_not_hide_the_other_files() {
        let root = written(
            "links",
            &[
                ("a.sh".into(), "source ./self.sh\na=1\n".into()),
                ("directory.sh/b.sh".into(), "b=1\n".into()),
                ("closed/c.sh".into(), "c=1\n".into()),
            ],
        );
        symlink(&root, root.join("loop")).unwrap();
        symlink(root.join("self.sh"), root.join("self.sh")).unwrap();
        symlink(root.join("nowhere"), root.join("broken.sh")).unwrap();
        symlink("/dev/zero", root.join("endless.sh")).unwrap();
        let closed = root.join("closed");
        let set_mode =
            |mode| fs::set_permissions(&closed, fs::Permissions::from_mode(mode)).unwrap();
        set_mode(0);
        let index = load(&root, &Settings::default());
        set_mode(0o755);
        for name in ["a.sh", "directory.sh/b.sh"] {
            assert!(index.file(&root.join(name)).is_some(), "{name}");
        }
        for name in ["endless.sh", "broken.sh", "self.sh", "loop/a.sh"] {
            assert!(index.file(&root.join(name)).is_none(), "{name}");
        }
    }

    /// 開いている文書の `source` の先が、パイプに変わる。
    #[test]
    fn a_file_replaced_by_a_pipe_does_not_stop_the_server() {
        let root = written(
            "replaced",
            &[
                ("a.sh".into(), "source ./b.sh\n".into()),
                ("b.sh".into(), "b=1\n".into()),
            ],
        );
        let (a, b) = (root.join("a.sh"), root.join("b.sh"));
        let mut client = Client::open(&root, &json!({}));
        client.did_open(&a, "source ./b.sh\necho \"$b\"\n");
        answer_everything(&mut client, &a, (1, 7));
        fs::remove_file(&b).unwrap();
        make_pipe(&b);
        client.file_changed(&b, 2);
        within("pipe", || answer_everything(&mut client, &a, (1, 7)));
        client.finish();
    }
}

/// 構文木と索引だけで答える要求の、すべてに答えること。
///
/// 外部のコマンドの時間は、サーバーの速さではないので、ここでは測らない。
fn answer_everything(client: &mut Client, path: &Path, (line, column): (usize, usize)) {
    let document = json!({"textDocument": {"uri": uri(path)}});
    let place = at(path, line, column);
    let mut references = place.clone();
    references["context"] = json!({"includeDeclaration": true});
    let mut rename = place.clone();
    rename["newName"] = json!("renamed");
    for (method, params) in [
        ("textDocument/definition", &place),
        ("textDocument/documentHighlight", &place),
        ("textDocument/documentSymbol", &document),
        ("textDocument/prepareRename", &place),
        ("textDocument/references", &references),
        ("textDocument/rename", &rename),
        ("workspace/symbol", &json!({"query": "a"})),
    ] {
        within(method, || {
            let id = client.send(method, params);
            let response = client.response(id);
            // 大きすぎる答えなど、理由のある断りはよい。
            assert_ne!(response["error"]["code"], -32603, "{method}: {response}");
        });
    }
}

#[test]
fn large_documents_are_answered_quickly() {
    let root = written("answers", &[("s.sh".into(), "a=1\n".into())]);
    let mut client = Client::open(&root, &json!({}));
    for (name, source, place) in [
        ("same.sh", "echo \"$a\"; a=1\n".repeat(20_000), (0, 7)),
        ("names.sh", many("a#=1; echo $a#\n", 20_000), (10_000, 1)),
        ("line.sh", many("a=#; ", 20_000), (0, 50_000)),
        ("deep.sh", nested("f#() {\na=1\n", "}\n", 2000), (3999, 0)),
        ("shell.sh", nested("( a=1\n", ")\n", 2000), (1999, 2)),
        ("open.sh", "if a; then a=$(\n".repeat(2000), (1999, 11)),
        (
            "functions.sh",
            many("f#() { a; }\na() { f#; }\n", 5000),
            (1, 0),
        ),
    ] {
        let path = root.join(name);
        client.did_open(&path, &source);
        answer_everything(&mut client, &path, place);
        client.did_close(&path);
    }
    client.finish();
}

/// 長い文書に、続けて打つ。
#[test]
fn typing_in_a_large_document_keeps_up() {
    let root = written("typing", &[]);
    let path = root.join("a.sh");
    let source = many("f#() { local a=1; echo \"$a\"; }\n", 5000);
    let mut client = Client::open(&root, &json!({}));
    client.did_open(&path, &source);
    within("typing", || {
        for at in 0..30 {
            let place = json!({"line": 2500, "character": at});
            let range = json!({"start": place, "end": place});
            client.did_change(&path, &json!([{"range": range, "text": "x"}]));
        }
        answer_everything(&mut client, &path, (2500, 3));
    });
    client.finish();
}

/// 開いている間に、作業フォルダーごと消える。
#[test]
fn a_directory_that_disappears_does_not_stop_the_server() {
    let root = written(
        "gone",
        &[
            ("work/a.sh".into(), "source ./lib/b.sh\n".into()),
            ("work/lib/b.sh".into(), "gone=1\n".into()),
        ],
    );
    let work = root.join("work");
    let path = work.join("a.sh");
    let text = "source ./lib/b.sh\necho \"$gone\"\n";
    let mut client = Client::open(&work, &json!({}));
    client.did_open(&path, text);
    answer_everything(&mut client, &path, (1, 7));
    fs::remove_dir_all(&work).unwrap();
    // 中のファイルは、1 つずつ知らされない。
    client.file_changed(&work, 3);
    answer_everything(&mut client, &path, (1, 7));
    let symbols = client.request("workspace/symbol", &json!({"query": "gone"}));
    assert_eq!(symbols.as_array().map_or(0, Vec::len), 0, "{symbols}");
    // 開いている文書は、ディスクになくても使える。
    client.did_change(&path, &json!([{"text": "here=1\n"}]));
    answer_everything(&mut client, &path, (0, 0));
    client.did_close(&path);
    assert!(
        !client
            .request("workspace/symbol", &json!({"query": ""}))
            .is_string()
    );
    client.finish();
}

/// ディスクにない場所の文書も、保存していない文書も開ける。
#[test]
fn documents_without_a_place_are_answered() {
    let root = written("nowhere", &[]);
    let mut client = Client::open(&root.join("missing"), &json!({}));
    for path in ["untitled:Untitled-1", "untitled:a/../b", "git:/a.sh?x#y"] {
        let path = Path::new(path);
        client.did_open(path, "source ./a.sh\nsource ~/x\na=1\necho $a\n");
        answer_everything(&mut client, path, (3, 6));
    }
    let missing = root.join("missing/also/a.sh");
    client.did_open(&missing, "source ../../b.sh\na=1\n");
    answer_everything(&mut client, &missing, (1, 0));
    client.finish();
}

/// 索引と文書を、大きさだけの理由で食い違わせない。
#[test]
fn a_document_that_grows_too_large_loses_its_declarations_and_gets_them_back() {
    let root = written("grows", &[]);
    let path = root.join("a.sh");
    let mut client = Client::open(&root, &json!({}));
    client.did_open(&path, "small=1\n");
    let large = format!("small=1\n#{}\n", "a".repeat(MAX_SOURCE));
    client.did_change(&path, &json!([{"text": large}]));
    let found = client.request("workspace/symbol", &json!({"query": "small"}));
    assert_eq!(found.as_array().map_or(0, Vec::len), 0, "{found}");
    client.did_change(&path, &json!([{"text": "small=1\n"}]));
    answer_everything(&mut client, &path, (0, 0));
    client.finish();
}

/// 開いている文書の組を、多くのスレッドで同時に尋ねられても、答えが混ざらない。
#[test]
fn many_requests_at_once_are_answered_once_each() {
    let files = (0..20).map(|at| (format!("s{at}.sh"), format!("a{at}=1\necho $a{at}\n")));
    let files: Vec<_> = files.collect();
    let root = written("burst", &files);
    let mut client = Client::open(&root, &json!({}));
    for (name, text) in &files {
        client.did_open(&root.join(name), text);
    }
    let methods = ["definition", "documentHighlight", "prepareRename"];
    let sent: Vec<i64> = (0..600)
        .map(|turn| {
            let path = root.join(&files[turn % files.len()].0);
            let method = format!("textDocument/{}", methods[turn % methods.len()]);
            client.send(&method, &at(&path, 1, 7))
        })
        .collect();
    within("burst", || {
        for id in sent {
            assert!(client.response(id).get("result").is_some());
        }
    });
    assert_eq!(
        client
            .others
            .iter()
            .filter(|other| other["id"] != Value::Null)
            .count(),
        0
    );
    client.finish();
}

#[test]
fn the_index_survives_paths_that_do_not_exist() {
    let index = Index::new([(Arc::from(Path::new("/p/a.sh")), Arc::default())]);
    assert_eq!(ask(&index, Path::new("/none")), 0);
}

/// 長いパイプラインの途中で終わる文書。tree-sitter は、止められないまま、長さの 2 乗の時間とメモリを使う。
#[test]
fn a_pipeline_that_is_too_long_does_not_stop_the_server() {
    let root = client::project("extreme-pipeline", &[("a.sh", ""), ("b.sh", "")]);
    let (long, other) = (root.join("a.sh"), root.join("b.sh"));
    let mut client = Client::open(&root, &json!({}));
    client.did_open(&other, "f() { :; }\nf\n");

    let start = Instant::now();
    client.did_open(&long, &many("a# | ", 30_000));
    for at in 0..20 {
        let place = json!({"line": 0, "character": at});
        let range = json!({"start": place, "end": place});
        client.did_change(&long, &json!([{"range": range, "text": "x"}]));
        client.definition(&long, (0, 1));
    }
    // ほかの文書には、いつもどおり答える。
    assert_eq!(client.defined(&other, (1, 0)), [("b.sh".to_owned(), 0)]);
    let elapsed = start.elapsed();
    assert!(elapsed < Duration::from_secs(5), "{elapsed:?}");

    // 短くすれば、すぐ元に戻る。
    client.did_change(&long, &json!([{"text": "g() { :; }\ng\n"}]));
    assert_eq!(client.defined(&long, (1, 0)), [("a.sh".to_owned(), 0)]);
}
