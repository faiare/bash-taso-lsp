//! ホバー。
#![cfg(unix)]

use std::fs;
use std::io::{Read as _, Write as _};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use taso_lsp_testing::client::Client;

use client::{at, place, project, rules, write_file};

#[allow(dead_code, reason = "一部の項目だけを使う")]
mod client;

/// 引数を記録し、`tool` と `ls` だけを知っている man。`slow` がある間は終わらない。
const MAN: &str = r#"#!/bin/sh
here=$(dirname "$0")
echo "$@" >> "$here/asked"
if [ -e "$here/slow" ]; then
  : > "$here/started"
  exec sleep 60
fi
case "$4" in
tool | ls | ex) printf 'X(1)  X(1)\n\nN\bNA\bAM\bME\bE\n    %s - does "it"\n\nv1  X(1)\n' "$4" ;;
*) exit 1 ;;
esac
"#;

struct Project {
    root: PathBuf,
    client: Client,
}

impl Project {
    fn open(name: &str, files: &[(&str, &str)], markdown: bool, endpoint: &str) -> Self {
        let root = project(&format!("hover-{name}"), files);
        let bin = root.join("bin");
        for command in ["man", "tool", "ls", "ex"] {
            let text = if command == "man" { MAN } else { "#!/bin/sh\n" };
            let path = bin.join(command);
            write_file(&path, text);
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let path = std::env::var("PATH").unwrap();
        let mut server = Command::new(env!("CARGO_BIN_EXE_bash-taso-lsp"));
        server
            .env("PATH", format!("{}:{path}", bin.display()))
            .env("EXPLAINSHELL_ENDPOINT", endpoint)
            .env("NO_PROXY", "127.0.0.1");
        let mut client = Client::start(server, "shellscript", rules::check_use);
        let formats = if markdown {
            json!(["markdown", "plaintext"])
        } else {
            json!(["plaintext"])
        };
        let capabilities = json!({"textDocument": {"hover": {"contentFormat": formats}}});
        client.initialize(&root, &capabilities);
        Self { root, client }
    }

    /// `file` の `(行, 列)` のホバーの文。なければ `None`。
    fn hover(&mut self, file: &str, (line, column): (usize, usize)) -> Option<String> {
        let params = at(&self.root.join(file), line, column);
        let hover = self.client.request("textDocument/hover", &params);
        if hover.is_null() {
            return None;
        }
        Some(hover["contents"]["value"].as_str().unwrap().to_owned())
    }

    fn asked(&self) -> String {
        fs::read_to_string(self.root.join("bin/asked")).unwrap_or_default()
    }
}

const DECLARED: &str = "\
# about hello
#
#   with ``` marks
hello() { :; }

hello a
tool -x
# override
ls() { :; }
ls
exit 1
name=1
echo $name $! ${!name}
source ./other.sh
far
source=2
echo $source
echo $none
";

#[test]
fn declarations_and_commands_are_explained() {
    let other = "# far away\nfar() { :; }\n";
    let files = [
        ("a.sh", DECLARED),
        ("sub/b.sh", "ls\nex\n"),
        ("other.sh", other),
    ];
    let mut project = Project::open("declared", &files, true, "");
    let mut at = |needle| project.hover("a.sh", place(DECLARED, needle));
    assert_eq!(
        at("hello a").unwrap(),
        "Function: **hello** - *defined on line 4*\n\n````txt\nabout hello\n\n  with ``` marks\n````"
    );
    assert_eq!(
        at("tool").unwrap(),
        "```man\nNAME\n    tool - does \"it\"\n```"
    );
    assert_eq!(
        at("ls\nexit").unwrap(),
        "Function: **ls** - *defined on line 9*\n\n```txt\noverride\n```"
    );
    assert!(at("exit").unwrap().starts_with("```man\nexit: exit [n]\n"));
    assert_eq!(
        at("name $!").unwrap(),
        "Variable: **name** - *defined on line 12*"
    );
    assert_eq!(
        at("far\n").unwrap(),
        "Function: **far** - *defined in other.sh*\n\n```txt\nfar away\n```"
    );
    // 組み込みコマンドと同じ名前の変数。
    assert_eq!(
        at("source\necho $none").unwrap(),
        "Variable: **source** - *defined on line 16*"
    );
    assert!(at("source ./").unwrap().starts_with("```man\nsource: "));
    // 宣言のある行、コメント、引数、知らない変数、`!` のつく展開、空行。
    for needle in [
        "hello()",
        "about",
        "-x",
        "none",
        "! ${",
        "!name",
        "name=1",
        "\n\nhello a",
    ] {
        assert_eq!(at(needle), None, "{needle}");
    }
    // 宣言が見えなければ、外部のコマンド。名前の似た組み込みコマンド（exec）とは間違えない。
    assert!(
        project
            .hover("sub/b.sh", (0, 1))
            .unwrap()
            .contains("ls - does")
    );
    assert!(
        project
            .hover("sub/b.sh", (1, 1))
            .unwrap()
            .contains("ex - does")
    );
    assert!(
        project
            .asked()
            .lines()
            .all(|line| line.starts_with("-P cat -- "))
    );
}

#[test]
fn plain_text_is_sent_when_markdown_is_not_accepted() {
    let source = "# note\nf() { :; }\nf\ntool\n";
    let mut project = Project::open("plain", &[("a.sh", source)], false, "");
    assert_eq!(
        project.hover("a.sh", (2, 0)).unwrap(),
        "Function: f - defined on line 2\n\nnote"
    );
    assert_eq!(
        project.hover("a.sh", (3, 0)).unwrap(),
        "NAME\n    tool - does \"it\""
    );
}

#[test]
fn unfinished_documents_are_explained() {
    let source = "if true; then\n  tool a\n";
    let mut project = Project::open("unfinished", &[("a.sh", source)], true, "");
    assert!(
        project
            .hover("a.sh", (1, 3))
            .unwrap()
            .contains("tool - does")
    );
}

#[test]
fn cancelled_documentation_is_asked_again() {
    let mut project = Project::open("cancelled", &[("a.sh", "tool\n")], true, "");
    let slow = project.root.join("bin/slow");
    fs::write(&slow, "").unwrap();
    let params = at(&project.root.join("a.sh"), 0, 0);
    let id = project.client.send("textDocument/hover", &params);
    let deadline = Instant::now() + Duration::from_secs(20);
    while !project.root.join("bin/started").exists() {
        assert!(Instant::now() < deadline, "man が呼ばれない");
        thread::sleep(Duration::from_millis(10));
    }
    project.client.notify("$/cancelRequest", &json!({"id": id}));
    assert!(project.client.response(id)["error"].is_object());
    fs::remove_file(slow).unwrap();
    assert!(project.hover("a.sh", (0, 0)).is_some());
    let asked = project.asked();
    assert!(project.hover("a.sh", (0, 0)).is_some());
    assert_eq!(project.asked(), asked, "控えを使わない");
}

/// `answers` を順に返すサーバーと、届いた要求の 1 行目。
fn explainshell(answers: Vec<(u16, String)>) -> (String, Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/", listener.local_addr().unwrap());
    let (sender, asked) = channel();
    thread::spawn(move || {
        for (status, body) in answers {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut byte = [0];
            while !request.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap() > 0 {
                request.push(byte[0]);
            }
            let request = String::from_utf8(request).unwrap();
            sender.send(request.lines().next().unwrap().to_owned()).ok();
            // 移動の知らせでは、`body` を移動先とする。
            let (location, body) = if status == 302 {
                (format!("Location: {body}\r\n"), String::new())
            } else {
                (String::new(), body)
            };
            let length = body.len();
            write!(
                stream,
                "HTTP/1.1 {status} X\r\n{location}Content-Length: {length}\r\nConnection: close\r\n\r\n{body}"
            )
            .unwrap();
        }
    });
    (endpoint, asked)
}

fn answer(matches: &Value) -> (u16, String) {
    (200, json!({"matches": matches}).to_string())
}

#[test]
fn explainshell_comes_first() {
    let source = "tool -l é😀 @a\nx=1\necho $x\nf() { :; }\nf\n";
    let help = |start, end, html| json!([{"start": start, "end": end, "helpHTML": html}]);
    let (endpoint, asked) = explainshell(vec![
        answer(&help(0, 4, "does <b>it</b>")),
        answer(&help(5, 7, "<b>-l</b> use a_long <script>x</script>format")),
        // 位置は、UTF-16 でもバイトでもなく、文字で数える。
        answer(&help(11, 13, "at")),
        (500, "{}".into()),
        (200, "not JSON".into()),
        answer(&json!([])),
        answer(&help(0, 1, "<i></i>")),
    ]);
    let mut project = Project::open("explainshell", &[("a.sh", source)], true, &endpoint);
    let mut hover = |place| project.hover("a.sh", place);
    assert_eq!(hover((0, 0)).unwrap(), "does **it**");
    let request = asked.recv().unwrap();
    assert_eq!(request, "GET /explain?cmd=tool HTTP/1.1");
    assert_eq!(hover((0, 6)).unwrap(), "**\\-l** use a\\_long format");
    let request = asked.recv().unwrap().replace('+', "%20").to_lowercase();
    let expected = "get /explain?cmd=tool%20-l%20%c3%a9%f0%9f%98%80%20%40a http/1.1";
    assert_eq!(request, expected);
    assert_eq!(hover((0, 12)).unwrap(), "at");
    // 失敗したら、ほかの説明に移る。
    for _ in 0..3 {
        assert!(hover((0, 0)).unwrap().contains("tool - does"));
    }
    assert!(hover((4, 0)).unwrap().starts_with("Function: **f**"));
    assert_eq!(asked.try_iter().count(), 5);
    // 変数は尋ねない。
    assert!(hover((2, 6)).unwrap().starts_with("Variable: **x**"));
    assert_eq!(asked.try_iter().count(), 0);
}

/// 移動先に従うと、設定していない所にコマンドを送る。
#[test]
fn explainshell_cannot_redirect() {
    let found = json!([{"start": 0, "end": 4, "helpHTML": "inside"}]);
    let (inner, reached) = explainshell(vec![answer(&found)]);
    let target = format!("{inner}explain?cmd=tool");
    let (endpoint, asked) = explainshell(vec![(302, target)]);
    let mut project = Project::open("redirect", &[("a.sh", "tool\n")], true, &endpoint);
    let shown = project.hover("a.sh", (0, 0)).unwrap();
    assert!(shown.contains("tool - does"), "{shown}");
    assert_eq!(asked.try_iter().count(), 1);
    assert_eq!(reached.try_iter().count(), 0);
}

/// ファイルと関数の名前は、リンクや画像にならない。
#[test]
fn names_are_not_read_as_markdown() {
    let library = "b_c() { :; }\n_x_\\*y() { :; }\n";
    let file = "![x](https:/evil.example/`_a_`<b>&amp;/l_i.sh";
    let source = format!("source './{file}'\nb_c\n_x_\\*y\n");
    let mut project = Project::open("names", &[("a.sh", &source), (file, library)], true, "");
    let place = r"!\[x\](https:/evil.example/\`\_a\_\`\<b\>\&amp;/l_i.sh";
    assert_eq!(
        project.hover("a.sh", (1, 0)).unwrap(),
        format!("Function: **b_c** - *defined in {place}*")
    );
    assert_eq!(
        project.hover("a.sh", (2, 0)).unwrap(),
        format!(r"Function: **\_x\_\\\*y** - *defined in {place}*")
    );
}

#[test]
fn odd_endpoints_are_not_used() {
    let written = Path::new(env!("CARGO_TARGET_TMPDIR")).join("hover-written");
    let endpoint = format!("-o{}", written.display());
    let mut project = Project::open("endpoint", &[("a.sh", "tool\n")], true, &endpoint);
    assert!(
        project
            .hover("a.sh", (0, 0))
            .unwrap()
            .contains("tool - does")
    );
    assert!(!written.exists());
    let errors = project.client.finish();
    assert!(errors.contains("not an http or https URL"), "{errors}");
}
