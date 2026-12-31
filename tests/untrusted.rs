//! 信用できないプロジェクトを開いたとき。

#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::process::Command;

use serde_json::json;
use taso_lsp_testing::client::Client;

use client::{at, project, rules, uri, write_file};

#[allow(dead_code, reason = "一部の項目だけを使う")]
mod client;

fn command(path: &Path, text: &str) {
    write_file(path, text);
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// `PATH` に相対の項目があっても、作業フォルダーの中のコマンドは動かない。
#[test]
fn commands_beside_the_document_are_not_run() {
    let root = project("untrusted-path", &[("sub/a.sh", "#!/bin/bash\nls -l\n")]);
    let ran = root.join("ran");
    for name in ["shellcheck", "shfmt", "man", "curl", "bash"] {
        for directory in ["", "sub", "sub/bin"] {
            let text = format!("#!/bin/sh\necho {name} >> '{}'\n", ran.display());
            command(&root.join(directory).join(name), &text);
        }
    }
    for path in [".:/usr/bin:/bin", ":bin:/usr/bin:/bin", "."] {
        let mut server = Command::new(env!("CARGO_BIN_EXE_bash-taso-lsp"));
        server
            .current_dir(&root)
            .env("PATH", path)
            .env("EXPLAINSHELL_ENDPOINT", "http://127.0.0.1:9");
        let mut client = Client::start(server, "shellscript", rules::check_use);
        client.initialize(&root, &json!({}));
        let file = root.join("sub/a.sh");
        let document = json!({"textDocument": {"uri": uri(&file)}});
        client.request("textDocument/diagnostic", &document);
        client.request("textDocument/hover", &at(&file, 1, 0));
        client.request("textDocument/completion", &at(&file, 1, 5));
        client.did_open(&file, "ls\n");
        let options = json!({"tabSize": 2, "insertSpaces": true});
        let format = json!({"textDocument": {"uri": uri(&file)}, "options": options});
        client.request("textDocument/formatting", &format);
        client.finish();
        let ran = fs::read_to_string(&ran).unwrap_or_default();
        assert_eq!(ran, "", "PATH={path}");
    }
}
