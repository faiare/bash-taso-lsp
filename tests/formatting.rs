//! 整形。shfmt の代わりに、受け取ったものを記録して、決まった結果を返すシェルスクリプトを使う。

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use bash_taso_lsp::editorconfig::{self, File};
use bash_taso_lsp::external::shfmt::{Indent, arguments};
use bash_taso_lsp::formatting::{Edit, difference};
use bash_taso_lsp::settings::Shfmt;

#[allow(dead_code, reason = "一部の項目だけを使う")]
mod client;
use client::project;

// 違う行だけの編集。

fn changes(before: &str, after: &str) -> Vec<Edit> {
    difference(before, after, &AtomicBool::new(false)).unwrap()
}

fn apply(source: &str, edits: &[Edit]) -> String {
    let mut output = String::new();
    let mut at = 0;
    for edit in edits {
        let start = edit.range.start as usize;
        assert!(at <= start, "順に並んでいない: {edits:?}");
        output.push_str(&source[at..start]);
        output.push_str(&edit.text);
        at = edit.range.end as usize;
    }
    output + &source[at..]
}

/// 編集の、置き換える文字列と、置き換えた後の文字列。
#[track_caller]
fn check_changes(before: &str, after: &str, expected: &[(&str, &str)]) {
    let edits = changes(before, after);
    let found: Vec<_> = edits
        .iter()
        .map(|edit| (edit.range.of(before), &*edit.text))
        .collect();
    assert_eq!(found, expected);
}

#[test]
fn only_changed_lines_are_edited() {
    check_changes("a\nb\n", "a\nb\n", &[]);
    check_changes("", "", &[]);
    check_changes("a\n  b\nc\n", "a\n\tb\nc\n", &[("  b\n", "\tb\n")]);
    // 足すだけ、消すだけ。
    check_changes("a\nc\n", "a\nb\nc\n", &[("", "b\n")]);
    check_changes("a\n\n\nb\n", "a\n\nb\n", &[("\n", "")]);
    check_changes("a\n\n\n", "a\n", &[("\n\n", "")]);
    check_changes("\n\n", "", &[("\n\n", "")]);
    // 終わりの改行。
    check_changes("a\nb", "a\nb\n", &[("b", "b\n")]);
    // 離れた変更は、別の編集にする。間の `fi` は、何度も現れても残る。
    check_changes(
        "if a\n b\nfi\nif あ\n c\nfi\n",
        "if a\n\tb\nfi\nif あ\n\tc\nfi\n",
        &[(" b\n", "\tb\n"), (" c\n", "\tc\n")],
    );
}

#[test]
fn line_endings_are_kept() {
    check_changes("a\r\nb\r\n", "a\nb\n", &[]);
    check_changes("a\r\n b\r\nc\r\n", "a\n\tb\nc\n", &[(" b\r\n", "\tb\r\n")]);
    // 混ざっているときは、変わらない行をそのままにし、変わる行は多いほうに揃える。
    check_changes(
        "a\r\nb\n c\nd\r\ne\r\n",
        "a\nb\n\tc\nd\ne\n",
        &[(" c\n", "\tc\r\n")],
    );
    check_changes("a\nb\n c\r\nd\n", "a\nb\n\tc\nd\n", &[(" c\r\n", "\tc\n")]);
    // 改行の一部でない `\r`。
    check_changes("a\r\r\nb\r\n", "a\nb\n", &[("a\r\r\n", "a\r\n")]);
    check_changes("a\rb\n", "a\rb\n", &[]);
}

/// 小さな並びをすべて試して、編集を当てると結果になることを確かめる。
#[test]
fn edits_lead_to_the_result() {
    let texts: Vec<String> = (0..3_usize.pow(5))
        .map(|number| {
            let lines = (0..5).map(|place| match number / 3_usize.pow(place) % 3 {
                0 => "a\n",
                1 => "b\n",
                _ => "",
            });
            lines.collect()
        })
        .collect();
    for before in &texts {
        for after in &texts {
            assert_eq!(&apply(before, &changes(before, after)), after);
        }
    }
}

#[test]
fn large_documents_do_not_take_quadratic_time() {
    let started = Instant::now();
    let source = |indent: &str| -> String {
        let functions = (0..40_000).map(|number| {
            format!("f{number}() {{\n{indent}if a; then\n{indent}{indent}b\n{indent}fi\n}}\n\n")
        });
        functions.collect()
    };
    let (before, after) = (source("  "), source("\t"));
    let edits = changes(&before, &after);
    assert_eq!(apply(&before, &edits), after);
    assert_eq!(edits.len(), 40_000);
    // 1 度だけ現れる行がないもの。
    let (before, after) = ("a\nb\n".repeat(100_000), "b\nc\na\n".repeat(100_000));
    assert_eq!(apply(&before, &changes(&before, &after)), after);
    assert!(started.elapsed() < Duration::from_secs(20));
}

#[test]
fn cancelled_work_is_dropped() {
    assert_eq!(difference("a\n", "b\n", &AtomicBool::new(true)), None);
}

// `.editorconfig`。

#[track_caller]
fn check_glob(glob: &str, matching: &[&str], others: &[&str]) {
    let file = File::parse(&format!("[{glob}]\nfound = yes\n"));
    let matches = |path: &str| {
        let mut found = BTreeMap::new();
        file.apply(path, &mut found);
        !found.is_empty()
    };
    for path in matching {
        assert!(matches(path), "[{glob}] が {path} に当たらない");
    }
    for path in others {
        assert!(!matches(path), "[{glob}] が {path} に当たる");
    }
}

#[test]
fn names_of_sections_are_globs() {
    check_glob("*", &["a.sh", "b/a.sh", ".profile"], &[]);
    check_glob("*.sh", &["a.sh", "b/c/a.sh", ".sh"], &["a.bash", "a.sh/b"]);
    check_glob("a.sh", &["a.sh", "b/a.sh"], &["aa.sh", "A.sh"]);
    check_glob("/a.sh", &["a.sh"], &["b/a.sh"]);
    check_glob("b/*.sh", &["b/a.sh"], &["a.sh", "b/c/a.sh", "c/b/a.sh"]);
    check_glob("b/**.sh", &["b/a.sh", "b/c/a.sh"], &["a.sh"]);
    check_glob("b/**/a.sh", &["b/a.sh", "b/c/d/a.sh"], &["b/ca.sh", "a.sh"]);
    check_glob("**/a.sh", &["a.sh", "b/c/a.sh"], &["ba.sh"]);
    check_glob("**/**/a.sh", &["a.sh", "b/a.sh"], &[]);
    check_glob("b**a.sh", &["ba.sh", "c/bba.sh"], &["a.sh"]);
    check_glob("b/**", &["b/a", "b/c/a"], &["b", "c/b/a"]);
    check_glob("?.sh", &["a.sh", "あ.sh"], &[".sh", "ab.sh"]);
    check_glob("a/b?c", &["a/bdc"], &["a/b/c"]);
}

#[test]
fn choices_and_numbers_are_understood() {
    check_glob("*.{sh,bash}", &["a.sh", "b/a.bash"], &["a.zsh", "a."]);
    check_glob("a{,.sh}", &["a", "a.sh"], &["a.bash"]);
    check_glob("{a,b{c,d}}.sh", &["a.sh", "bc.sh", "bd.sh"], &["b.sh"]);
    check_glob("{b/a,c}.sh", &["b/a.sh", "c.sh"], &["a.sh"]);
    // 選べないものは、ただの文字。
    check_glob("{a}.sh", &["{a}.sh"], &["a.sh"]);
    check_glob("{}.sh", &["{}.sh"], &[".sh"]);
    check_glob("{a,b.sh", &["{a,b.sh"], &["a.sh"]);
    check_glob("a}.sh", &["a}.sh"], &[]);
    check_glob("\\{a,b\\}", &["{a,b}"], &["a"]);
    check_glob("@(a|b)", &["@(a|b)"], &["a"]);

    check_glob("{3..12}", &["3", "10", "+5"], &["2", "13", "03", "3a", ""]);
    check_glob("a{-3..3}b", &["a-3b", "a0b", "a3b"], &["a-4b", "ab", "a-b"]);
    check_glob("{12..3}", &["7"], &["1"]);
    check_glob("{1..99}9", &["19", "999"], &["9"]);
    check_glob("{a..c}", &["{a..c}"], &["b"]);
    let long = "9".repeat(50);
    check_glob("{1..9}", &[], &[&long]);
}

#[test]
fn classes_are_understood() {
    check_glob("[ab].sh", &["a.sh", "b.sh"], &["c.sh", "ab.sh"]);
    check_glob("[a-c].sh", &["b.sh"], &["d.sh", "-.sh"]);
    check_glob("[!a-c].sh", &["d.sh"], &["b.sh"]);
    check_glob("[]a].sh", &["].sh", "a.sh"], &["b.sh"]);
    check_glob("[a\\]-].sh", &["].sh", "-.sh"], &["\\.sh"]);
    // `/` を含むか、閉じていないもの。
    check_glob("a[b/]c", &["a[b/]c"], &["abc", "a/c"]);
    check_glob("[ab", &["[ab"], &["a"]);
}

#[test]
fn heavy_globs_end_soon() {
    let started = Instant::now();
    let path = "a".repeat(2000);
    let globs = [
        "**a".repeat(1000),
        "{".repeat(4000),
        "{a,".repeat(1300),
        format!("{}{}", "{*,".repeat(800), "}".repeat(800)),
        "{1..9}*".repeat(500),
    ];
    for glob in globs {
        check_glob(&format!("{glob}!"), &[], &[&path]);
    }
    assert!(started.elapsed() < Duration::from_secs(20));
}

#[test]
fn pairs_are_read() {
    let text = "\u{feff}; c\r\nROOT = True\r\n\r\n[*]\r\n  Shell_Variant=MkSh \n# c\n\
                a = b = c # d\nempty =\nnothing\nroot = false\n[*.sh]\na = 2\nempty = UNSET\n";
    let file = File::parse(text);
    assert!(file.is_root);
    let mut found = BTreeMap::new();
    file.apply("a.sh", &mut found);
    let expected = [("a", "2"), ("root", "false"), ("shell_variant", "MkSh")];
    assert_eq!(found, expected.map(|(a, b)| (a.into(), b.into())).into());
    found.clear();
    file.apply("a", &mut found);
    assert_eq!((&*found["a"], &*found["empty"]), ("b = c # d", ""));
    assert!(!File::parse("[*]\nroot = true\n").is_root);
}

#[test]
fn nearer_files_win_up_to_the_root() {
    let root = project(
        "format-nearer",
        &[
            (".editorconfig", "root = true\n[*]\na = 0\nz = 0\n"),
            (
                "r/.editorconfig",
                "root = true\n[*]\na = 1\nb = 1\n[d/*.sh]\nc = 1\n",
            ),
            ("r/d/.editorconfig", "[*.sh]\nb = 2\n[r/d/*]\ne = 2\n"),
        ],
    );
    let found = editorconfig::properties(&root.join("r/d/a.sh"));
    let expected = [("a", "1"), ("b", "2"), ("c", "1")];
    assert_eq!(found, expected.map(|(a, b)| (a.into(), b.into())).into());
}

// 引数。

/// 本家の試験と同じ設定。
fn of_client() -> Shfmt {
    Shfmt {
        additional_arguments: vec!["-s".into()],
        binary_next_line: true,
        func_next_line: true,
        ..Shfmt::default()
    }
}

#[track_caller]
fn check_arguments(file: Option<&Path>, settings: &Shfmt, expected: &[&str]) {
    let found = arguments(file, Indent::Spaces(2), settings);
    let name = file.map(|file| format!("--filename={}", file.display()));
    let expected = expected.iter().map(|argument| match *argument {
        "NAME" => name.clone().unwrap(),
        argument => argument.to_owned(),
    });
    let found = found.iter().map(|argument| argument.to_str().unwrap());
    assert_eq!(found.collect::<Vec<_>>(), expected.collect::<Vec<_>>());
}

#[test]
fn arguments_come_from_the_client_or_the_editorconfig() {
    let shfmt = "[*]\nindent_style = space\nindent_size = 3\n";
    let on = "\nswitch_case_indent = true\nspace_redirects = true\nshell_variant = mksh\n";
    let off = "\nswitch_case_indent = false\nspace_redirects = false\n";
    let root = project(
        "format-arguments",
        &[
            (".editorconfig", "root = true\n"),
            ("other/.editorconfig", shfmt),
            ("on/.editorconfig", &format!("{shfmt}{on}")),
            ("off/.editorconfig", &format!("{shfmt}{off}")),
            ("elsewhere/.editorconfig", &format!("[*.bash]{on}")),
        ],
    );
    let of_client = of_client();
    let own = ["-s", "NAME", "-i=2", "-bn", "-fn", "-ln=auto"];
    for directory in ["none", "other", "elsewhere"] {
        let file = root.join(directory).join("a b.sh");
        check_arguments(Some(&file), &of_client, &own);
    }
    let on = root.join("on/a.sh");
    let expected = ["-s", "NAME", "-i=2", "-ci", "-sr", "-ln=mksh"];
    check_arguments(Some(&on), &of_client, &expected);
    // どれも偽でも、相手の設定は使わない。
    let off = root.join("off/a.sh");
    check_arguments(Some(&off), &of_client, &["-s", "NAME", "-i=2"]);

    let own = ["-s", "-i=2", "-bn", "-fn", "-ln=auto"];
    check_arguments(None, &of_client, &own);
    let ignoring = Shfmt {
        ignore_editorconfig: true,
        ..of_client
    };
    check_arguments(Some(&on), &ignoring, &own);
}

#[test]
fn every_setting_has_its_flag() {
    let settings = Shfmt {
        language_dialect: "posix".into(),
        binary_next_line: true,
        case_indent: true,
        func_next_line: true,
        keep_padding: true,
        simplify_code: true,
        space_redirects: true,
        ..Shfmt::default()
    };
    let expected = ["-i=2", "-bn", "-ci", "-fn", "-kp", "-s", "-sr", "-ln=posix"];
    check_arguments(None, &settings, &expected);
    let width = |indent| arguments(None, indent, &Shfmt::default())[0].clone();
    assert_eq!(width(Indent::Tabs), "-i=0");
    // 0 は、shfmt ではタブになる。
    assert_eq!(width(Indent::Spaces(0)), "-i=1");
    assert_eq!(width(Indent::Spaces(u32::MAX)), "-i=64");
}

/// 実行ファイルとのやり取り。
#[cfg(unix)]
mod server {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::thread;
    use std::time::{Duration, Instant};

    use serde_json::{Value, json};

    use super::client::{Client, project, uri, write_file};

    /// 引数と入力を記録し、`output` を返す。`errors` か `status` があれば、誤りで終わる。
    const FAKE: &str = r#"
here=$(dirname "$0")
printf '%s\n' "$@" >"$here/arguments"
cat >"$here/input"
if [ -e "$here/hangs" ]; then
    echo $$ >"$here/started"
    exec sleep 60
fi
if [ -e "$here/errors" ]; then
    cat "$here/errors" >&2
    exit 1
fi
cat "$here/output"
"#;

    /// 偽の shfmt を置いた作業フォルダー。
    struct Workspace {
        root: PathBuf,
        client: Client,
    }

    impl Workspace {
        fn new(name: &str) -> Self {
            let files = [(".editorconfig", "root = true\n"), ("fake/shfmt", FAKE)];
            let root = project(name, &files);
            // シェルに読ませるので、実行の許可は要らない。
            let shfmt = json!({
                "path": "/bin/sh",
                "additionalArguments": [root.join("fake/shfmt")],
            });
            let client = with_shfmt(&root, &shfmt);
            Self { root, client }
        }

        fn open(&mut self, name: &str, text: &str) -> PathBuf {
            let path = self.root.join(name);
            self.client.did_open(&path, text);
            path
        }

        fn write(&self, name: &str, text: &str) {
            write_file(&self.root.join("fake").join(name), text);
        }

        fn read(&self, name: &str) -> String {
            fs::read_to_string(self.root.join("fake").join(name)).unwrap()
        }

        fn wait_for(&self, name: &str) {
            let path = self.root.join("fake").join(name);
            let deadline = Instant::now() + Duration::from_secs(20);
            while !fs::read_to_string(&path).is_ok_and(|text| text.ends_with('\n')) {
                assert!(Instant::now() < deadline, "{name} ができない");
                thread::sleep(Duration::from_millis(10));
            }
        }
    }

    fn with_shfmt(root: &Path, shfmt: &Value) -> Client {
        let mut client = Client::start();
        let params = json!({
            "processId": null,
            "rootUri": uri(root),
            "locale": "en",
            "capabilities": {},
            "initializationOptions": {"shfmt": shfmt},
        });
        client.request("initialize", &params);
        client.notify("initialized", &json!({}));
        client
    }

    fn asked(path: &Path) -> Value {
        json!({
            "textDocument": {"uri": uri(path)},
            "options": {"tabSize": 2, "insertSpaces": true},
        })
    }

    fn formatting(client: &mut Client, path: &Path) -> Value {
        client.request("textDocument/formatting", &asked(path))
    }

    #[test]
    fn changed_lines_are_answered() {
        let mut workspace = Workspace::new("format-answered");
        let source = "if あ; then\r\n😀 a\r\nfi\r\n";
        let path = workspace.open("a b.sh", source);
        workspace.write("output", "if あ; then\n  😀 a\nfi\n");
        let edits = formatting(&mut workspace.client, &path);
        let expected = json!([{
            "range": {
                "start": {"line": 1, "character": 0}, "end": {"line": 2, "character": 0},
            },
            "newText": "  😀 a\r\n",
        }]);
        assert_eq!(edits, expected);
        assert_eq!(workspace.read("input"), source.replace("\r\n", "\n"));
        let name = format!("--filename={}", path.display());
        let arguments = format!("{name}\n-i=2\n-ln=auto\n-\n");
        assert_eq!(workspace.read("arguments"), arguments);

        // 変わらなければ、空の配列。保存していない編集も渡す。
        let changed = "if あ; then\r\n  😀 a\r\nfi\r\n";
        let client = &mut workspace.client;
        client.did_change(&path, &json!([{"text": changed}]));
        assert_eq!(formatting(client, &path), json!([]));
        let mut params = asked(&path);
        params["options"]["insertSpaces"] = json!(false);
        client.request("textDocument/formatting", &params);
        assert!(workspace.read("arguments").contains("\n-i=0\n"));
    }

    #[test]
    fn documents_without_files_have_no_name() {
        let mut workspace = Workspace::new("format-untitled");
        workspace.write("output", "a\n");
        let uri = "untitled:Untitled-1";
        let document = json!({
            "uri": uri, "languageId": "shellscript", "version": 1, "text": " a\n",
        });
        let client = &mut workspace.client;
        client.notify("textDocument/didOpen", &json!({"textDocument": document}));
        let mut params = asked(&workspace.root);
        params["textDocument"]["uri"] = json!(uri);
        let edits = client.request("textDocument/formatting", &params);
        assert_eq!(edits[0]["newText"], "a\n");
        assert_eq!(workspace.read("arguments"), "-i=2\n-ln=auto\n-\n");
    }

    /// 構文の誤りは知らせず、ほかの誤りは知らせる。
    #[test]
    fn failures_are_told_unless_the_document_is_being_written() {
        let mut workspace = Workspace::new("format-failures");
        let path = workspace.open("a.sh", "if a\n");
        let name = path.display();
        workspace.write("errors", &format!("{name}:1:1: \"if <cond>\" must end\n"));
        assert_eq!(formatting(&mut workspace.client, &path), Value::Null);

        let told = |workspace: &mut Workspace| {
            let id = workspace
                .client
                .send("textDocument/formatting", &asked(&path));
            workspace.client.response(id)["error"].clone()
        };
        workspace.write("errors", "unknown shell language: x\n");
        let error = told(&mut workspace);
        assert_eq!(error["code"], -32803);
        assert_eq!(error["message"], "shfmt failed: unknown shell language: x");
        workspace.write("errors", "");
        let error = told(&mut workspace);
        assert_eq!(error["message"], "shfmt failed: exit status: 1");
        // 何も書かないものに従って、文書を空にしない。
        fs::remove_file(workspace.root.join("fake/errors")).unwrap();
        workspace.write("output", "");
        let error = told(&mut workspace);
        assert_eq!(error["message"], "shfmt failed: the output is empty");
        workspace.write("output", "if a\n");
        assert_eq!(formatting(&mut workspace.client, &path), json!([]));
    }

    #[test]
    fn a_missing_command_is_recorded_once() {
        let root = project("format-missing", &[]);
        let path = root.join("a.sh");
        for (shfmt, times) in [("no-such-shfmt", 1), ("", 0)] {
            let mut client = with_shfmt(&root, &json!({ "path": shfmt }));
            client.did_open(&path, " a\n");
            for _ in 0..3 {
                assert_eq!(formatting(&mut client, &path), Value::Null);
            }
            let written = client.finish();
            assert_eq!(written.matches("cannot format").count(), times, "{written}");
        }
    }

    /// 片側だけの絵文字は、JSON では `\ud83d` としか書けない。
    #[test]
    fn documents_with_half_an_emoji_are_not_changed() {
        let mut workspace = Workspace::new("format-halves");
        workspace.write("output", "a\n");
        let path = workspace.open("a.sh", " a # 😀\n");
        let client = &mut workspace.client;
        assert_ne!(formatting(client, &path), Value::Null);
        let change = json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didChange",
            "params": {
                "textDocument": {"uri": uri(&path), "version": 100},
                "contentChanges": [{"text": " a # HALF\n"}],
            },
        });
        client.write(&change.to_string().replace("HALF", "\\ud83d"));
        assert_eq!(formatting(client, &path), Value::Null);
    }

    /// 文書が変わるか取り消されたら、待たずに応え、shfmt も止める。
    #[test]
    fn running_commands_are_stopped() {
        let mut workspace = Workspace::new("format-stopped");
        workspace.write("hangs", "");
        let path = workspace.open("a.sh", " a\n");
        for (cancels, code) in [(true, -32800), (false, -32801)] {
            let id = workspace
                .client
                .send("textDocument/formatting", &asked(&path));
            workspace.wait_for("started");
            let process = workspace.read("started");
            if cancels {
                let params = json!({ "id": id });
                workspace.client.notify("$/cancelRequest", &params);
            } else {
                let client = &mut workspace.client;
                client.did_change(&path, &json!([{"text": " b\n"}]));
            }
            let error = workspace.client.response(id)["error"].clone();
            assert_eq!(error["code"], code);
            let deadline = Instant::now() + Duration::from_secs(20);
            let is_running = || {
                let mut kill = std::process::Command::new("/bin/kill");
                let kill = kill.args(["-0", process.trim()]).output();
                kill.unwrap().status.success()
            };
            while is_running() {
                assert!(Instant::now() < deadline, "shfmt が残っている");
                thread::sleep(Duration::from_millis(10));
            }
            fs::remove_file(workspace.root.join("fake/started")).unwrap();
        }
    }
}
