//! 実行ファイルを起動し、LSP で話す。機能ごとの答えの中身は、`tests/<機能>.rs` で確かめる。

use std::fs;
use std::io::Write as _;
use std::path::Path;

use serde_json::{Value, json};

use client::{Client, at, project, uri, write_file};

#[allow(dead_code, reason = "一部の項目だけを使う")]
mod client;

/// 届いている変更が索引に入るまで待つ。宣言の一覧は、その後で答える。
fn ready(client: &mut Client, path: &Path) {
    client.request("textDocument/documentSymbol", &document(path));
}

fn document(path: &Path) -> Value {
    json!({"textDocument": {"uri": uri(path)}})
}

fn answer(client: &mut Client, id: &Value, result: Value) {
    let answer = json!({"jsonrpc": "2.0", "id": id, "result": result});
    client.write(&answer.to_string());
}

/// 診断を尋ね直すように頼む相手。
fn refreshing() -> Value {
    json!({"workspace": {"diagnostics": {"refreshSupport": true}}})
}

/// 頼まれた回数。頼まれるたびに応える。
fn refreshed(client: &mut Client, path: &Path) -> usize {
    ready(client, path);
    let others = std::mem::take(&mut client.others);
    for asked in &others {
        assert_eq!(asked["method"], "workspace/diagnostic/refresh");
        answer(client, &asked["id"], Value::Null);
    }
    others.len()
}

/// 届いている、設定の要求の番号。なければ、届くまで待つ。
fn asked_for_settings(client: &mut Client) -> Value {
    let is_asked = |sent: &Value| sent["method"] == "workspace/configuration";
    loop {
        if let Some(at) = client.others.iter().position(is_asked) {
            let sent = client.others.remove(at);
            let expected = json!({"items": [{"section": "bashIde"}]});
            assert_eq!(sent["params"], expected);
            return sent["id"].clone();
        }
        let sent = client.receive();
        client.others.push(sent);
    }
}

/// 設定の glob の、登録と取り消し。`null` は取り消し。
fn watched_globs(client: &mut Client) -> Vec<Value> {
    let is_about_glob = |sent: &mut Value| {
        let params = &sent["params"];
        let registered = &params["registrations"][0]["id"];
        let removed = &params["unregisterations"][0]["id"];
        [registered, removed].contains(&&json!("bash-taso-lsp/watching-wanted"))
    };
    let sent = client.others.extract_if(.., is_about_glob);
    let globs = sent.map(|sent| {
        let options = &sent["params"]["registrations"][0]["registerOptions"];
        options["watchers"][0]["globPattern"].clone()
    });
    globs.collect()
}

#[test]
fn only_what_is_used_is_announced() {
    let root = project("announced", &[("a.sh", "a=1\n")]);
    let mut client = Client::start();
    let result = client.initialize(&root, &json!({}));
    assert_eq!(result["serverInfo"]["name"], "bash-taso-lsp");
    let announced = &result["capabilities"];
    for provider in [
        "completionProvider",
        "definitionProvider",
        "diagnosticProvider",
        "documentFormattingProvider",
        "documentHighlightProvider",
        "documentSymbolProvider",
        "hoverProvider",
        "referencesProvider",
        "renameProvider",
        "workspaceSymbolProvider",
    ] {
        assert!(!announced[provider].is_null(), "{provider}");
    }
    assert_eq!(announced["positionEncoding"], "utf-16");
    assert_eq!(announced["textDocumentSync"]["change"], 2);
    assert_eq!(announced["renameProvider"], true);
    assert!(announced.get("codeActionProvider").is_none());
    assert!(announced["workspace"].get("workspaceFolders").is_none());

    let mut client = Client::start();
    let declared = json!({
        "general": {"positionEncodings": ["utf-16", "utf-8"]},
        "workspace": {"workspaceFolders": true},
        "textDocument": {
            "rename": {"prepareSupport": true},
            "codeAction": {"codeActionLiteralSupport": {"codeActionKind": {"valueSet": []}}},
        },
    });
    let result = client.initialize(&root, &declared);
    let announced = &result["capabilities"];
    assert_eq!(announced["positionEncoding"], "utf-8");
    assert_eq!(announced["renameProvider"]["prepareProvider"], true);
    assert!(announced["codeActionProvider"].is_object());
    let folders = &announced["workspace"]["workspaceFolders"];
    assert_eq!(folders["supported"], true);
}

#[test]
fn requests_out_of_turn_are_refused() {
    let root = project("turns", &[("a.sh", "")]);
    let path = root.join("a.sh");
    let mut client = Client::start();
    let code = |client: &mut Client, method: &str, params: &Value| {
        let id = client.send(method, params);
        client.response(id)["error"]["code"].clone()
    };
    let asked = document(&path);
    assert_eq!(
        code(&mut client, "textDocument/documentSymbol", &asked),
        -32002
    );
    // 初めの `initialize` が読めなくても、やり直せる。
    assert_eq!(code(&mut client, "initialize", &json!({})), -32602);
    // 話を始める前の知らせは、捨てる。
    client.notify("textDocument/didOpen", &json!({}));
    client.initialize(&root, &json!({}));
    let again = json!({"processId": null, "rootUri": null, "capabilities": {}});
    let id = client.send("initialize", &again);
    assert_eq!(client.response(id)["error"]["code"], -32600);
    ready(&mut client, &path);
    client.request("shutdown", &Value::Null);
    assert_eq!(
        code(&mut client, "textDocument/documentSymbol", &asked),
        -32600
    );
    client.notify("exit", &Value::Null);
    assert_eq!(client.exit_code(), Some(0));
}

#[test]
fn exit_codes_tell_whether_the_client_shut_down() {
    let root = project("closed", &[]);
    for (shuts_down, code) in [(true, 0), (false, 1)] {
        for sends_exit in [true, false] {
            let mut client = Client::open(&root, &json!({}));
            if shuts_down {
                client.request("shutdown", &Value::Null);
            }
            if sends_exit {
                client.notify("exit", &Value::Null);
            } else {
                client.close_input();
            }
            assert_eq!(client.exit_code(), Some(code));
        }
    }
    let mut client = Client::start();
    client.notify("exit", &Value::Null);
    assert_eq!(client.exit_code(), Some(1));
}

#[test]
fn messages_follow_the_locale() {
    let root = project("locale", &[]);
    for (locale, expected) in [
        (Some("ja-JP"), "扱わない要求"),
        (Some("fr"), "Unsupported request"),
        (None, "Unsupported request"),
    ] {
        let mut client = Client::start();
        client.initialize_in(locale, &root, &json!({}));
        client.send_as(&json!("x"), "textDocument/foldingRange", &Value::Null);
        let response = client.response_to(&json!("x"));
        assert_eq!(response["error"]["code"], -32601);
        let message = response["error"]["message"].as_str().unwrap();
        assert!(message.starts_with(expected), "{message}");
    }
}

/// 設定の答えを待つ間は、要求も待つ。
fn waiting(name: &str) -> (Client, std::path::PathBuf) {
    let root = project(name, &[("a.sh", "a=1\n")]);
    let declared = json!({"workspace": {"configuration": true}});
    let client = Client::open(&root, &declared);
    (client, root.join("a.sh"))
}

#[test]
fn cancelled_requests_are_answered_once_with_an_error() {
    let (mut client, path) = waiting("cancel");
    let settings = asked_for_settings(&mut client);
    let hover = client.send("textDocument/hover", &at(&path, 0, 0));
    let symbols = client.send("textDocument/documentSymbol", &document(&path));
    client.send_as(&json!("named"), "textDocument/hover", &at(&path, 0, 0));
    for id in [json!(hover), json!("named"), json!(hover), json!(999)] {
        client.notify("$/cancelRequest", &json!({"id": id}));
    }
    assert_eq!(client.response(hover)["error"]["code"], -32800);
    let named = client.response_to(&json!("named"));
    assert_eq!(named["error"]["code"], -32800);
    answer(&mut client, &settings, json!([null]));
    assert!(client.response(symbols).get("result").is_some());
    client.finish();
}

/// 前の内容の位置を尋ねた要求には答えず、位置を尋ねないものには、新しい内容で答える。
#[test]
fn edits_abandon_requests_about_positions() {
    let (mut client, path) = waiting("modified");
    let settings = asked_for_settings(&mut client);
    client.did_open(&path, "a=1\n");
    let hover = client.send("textDocument/hover", &at(&path, 0, 0));
    let symbols = client.send("textDocument/documentSymbol", &document(&path));
    // 内容の変わらない編集では、やめない。
    client.did_change(&path, &json!([{"text": "a=1\n"}]));
    let other = path.with_file_name("b.sh");
    client.did_open(&other, "b=1\n");
    let kept = client.send("textDocument/hover", &at(&other, 0, 0));
    client.did_change(&path, &json!([{"text": "b=1\n"}]));
    let response = client.response(hover);
    assert_eq!(response["error"]["code"], -32801, "{response}");
    answer(&mut client, &settings, json!([null]));
    for id in [symbols, kept] {
        assert!(client.response(id).get("result").is_some());
    }
    client.finish();
}

#[test]
fn broken_input_does_not_stop_the_server() {
    let root = project("broken", &[("a.sh", "a=1\n")]);
    let path = root.join("a.sh");
    let mut client = Client::open(&root, &json!({}));
    client.write("{");
    client.write("{\"jsonrpc\": \"2.0\"}");
    client.notify("textDocument/didOpen", &json!({"textDocument": 1}));
    let id = client.send("textDocument/hover", &json!({"textDocument": 1}));
    assert_eq!(client.response(id)["error"]["code"], -32602);
    // 開いていない文書の変更。
    client.did_change(&root.join("none.sh"), &json!([{"text": "a"}]));
    client.did_close(&root.join("none.sh"));
    client.did_open(&path, &"$(a ".repeat(100_000));
    ready(&mut client, &path);
    // 長さの読めないメッセージに本文が付いていても、その後ろを読む。
    write!(
        client.input,
        "Content-Length: a\r\n\r\n{{\"method\":\"b\"}}"
    )
    .unwrap();
    ready(&mut client, &path);
    let errors = client.finish();
    assert!(errors.contains("unreadable") && errors.contains("cannot read"));
}

/// 届かない長さを知らされても、落ちずに、入力が閉じたら終わる。
#[test]
fn a_message_that_never_ends_does_not_hold_the_server() {
    let root = project("endless", &[]);
    for length in ["18446744073709551615", "9999999999999999"] {
        let mut client = Client::open(&root, &json!({}));
        write!(client.input, "Content-Length: {length}\r\n\r\n{{}}").unwrap();
        client.close_input();
        assert_eq!(client.exit_code(), Some(1), "{length}");
    }
}

/// 索引を待っていた要求には、届いた順に答える。
#[test]
fn waiting_requests_are_answered_in_order() {
    const COUNT: i64 = 200;
    let names: Vec<String> = (0..300).map(|at| format!("{at}.sh")).collect();
    let files: Vec<_> = names.iter().map(|name| (&**name, "a=1\n")).collect();
    let root = project("order", &files);
    let mut client = Client::start();
    let params = json!({"processId": null, "rootUri": uri(&root), "capabilities": {}});
    let first = client.send("initialize", &params);
    client.notify("initialized", &json!({}));
    for _ in 0..COUNT {
        client.send("textDocument/documentSymbol", &document(&root.join("0.sh")));
    }
    client.response(first);
    // 2 つのスレッドで答えるので、少しは前後する。
    let distance: i64 = (0..COUNT)
        .map(|at| (client.receive()["id"].as_i64().unwrap() - first - 1 - at).abs())
        .sum();
    assert!(distance < COUNT * 10, "{distance}");
}

/// 診断が変わりうるたびに、尋ね直すように頼む。
#[test]
fn diagnostics_are_refreshed_when_files_change() {
    let root = project("refresh", &[("a.sh", "a=1\n"), ("sub/b.sh", "b=1\n")]);
    let path = root.join("a.sh");
    let mut client = Client::open(&root, &refreshing());
    assert_eq!(refreshed(&mut client, &path), 1);
    assert_eq!(refreshed(&mut client, &path), 0);
    write_file(&path, "changed=1\n");
    client.file_changed(&path, 2);
    assert_eq!(refreshed(&mut client, &path), 1);
    // ディレクトリごと消えたとき。
    fs::remove_dir_all(root.join("sub")).unwrap();
    client.file_changed(&root.join("sub"), 3);
    assert_eq!(refreshed(&mut client, &path), 1);
    // 開いて編集するだけなら、相手が自分で尋ねる。
    client.did_open(&path, "opened=1\n");
    client.did_change(&path, &json!([{"text": "edited=1\n"}]));
    assert_eq!(refreshed(&mut client, &path), 0);
    // 保存も、ほかの文書から読み込まれないものなら同じ。知らせが 2 通りで届いても変わらない。
    client.notify("textDocument/didSave", &document(&path));
    client.file_changed(&path, 2);
    assert_eq!(refreshed(&mut client, &path), 0);
    client.did_close(&path);
    assert_eq!(refreshed(&mut client, &path), 1);

    let mut client = Client::open(&root, &json!({}));
    client.file_changed(&path, 2);
    ready(&mut client, &path);
    assert!(client.others.is_empty(), "{:?}", client.others);
}

/// 保存したものを、ほかの文書の ShellCheck が読みうるなら、尋ね直すように頼む。
#[test]
fn saved_files_that_others_read_refresh_the_diagnostics() {
    let root = project(
        "refresh_read",
        &[
            ("lib.sh", "a=1\n"),
            ("known.sh", "source ./lib.sh\n"),
            ("quiet.sh", ""),
            ("other.sh", ""),
        ],
    );
    let (lib, quiet) = (root.join("lib.sh"), root.join("quiet.sh"));
    let mut client = Client::open(&root, &refreshing());
    assert_eq!(refreshed(&mut client, &lib), 1);
    let saved = |client: &mut Client, path: &Path| {
        client.notify("textDocument/didSave", &document(path));
        refreshed(client, path)
    };
    client.did_open(&lib, "a=1\n");
    client.did_open(&quiet, "b=1\n");
    // 開いていない `known.sh` が読み込む。
    assert_eq!(saved(&mut client, &lib), 1);
    assert_eq!(saved(&mut client, &quiet), 0);
    // 索引は、見つからなくてよいと書かれた `source` をたどらない。
    let other = root.join("other.sh");
    client.did_open(&other, "# shellcheck disable=SC1091\nsource ./quiet.sh\n");
    assert_eq!(saved(&mut client, &quiet), 1);
    assert_eq!(saved(&mut client, &other), 0);
    // ShellCheck の設定は、`source` されなくても使われる。
    let settings = root.join(".shellcheckrc");
    client.did_open(&settings, "disable=SC2086\n");
    assert_eq!(saved(&mut client, &settings), 1);
}

/// 相手が応えるまでは、何度変わっても、頼むのは 1 度だけ。
#[test]
fn refreshes_are_not_piled_up() {
    let root = project("refresh_once", &[("a.sh", "a=1\n")]);
    let path = root.join("a.sh");
    let mut client = Client::open(&root, &refreshing());
    for _ in 0..5 {
        client.file_changed(&path, 2);
        ready(&mut client, &path);
    }
    assert_eq!(refreshed(&mut client, &path), 1);
    // 待つ間に変わっていたので、応えた後に、もう 1 度頼む。
    assert_eq!(refreshed(&mut client, &path), 1);
    assert_eq!(refreshed(&mut client, &path), 0);
}

/// 編集で書いた `source` の先を読むと、尋ね直すように頼まれる。
#[test]
fn sourced_files_are_read_when_they_are_written() {
    let root = project(
        "sourcing",
        &[("a.sh", ""), ("lib/x", "x=1\n"), ("lib/😁", "y=1\n")],
    );
    let path = root.join("a.sh");
    for encoding in ["utf-16", "utf-8"] {
        let mut declared = refreshing();
        declared["general"] = json!({"positionEncodings": [encoding]});
        let mut client = Client::open(&root, &declared);
        assert_eq!(refreshed(&mut client, &path), 1);
        client.did_open(&path, "# あ😀\nsource ./lib/none\n");
        assert_eq!(refreshed(&mut client, &path), 0);
        let change = |line: u32, start: u32, end: u32, text: &str| {
            let place = |character: u32| json!({"line": line, "character": character});
            json!({"range": {"start": place(start), "end": place(end)}, "text": text})
        };
        // 順に当てる。初めのものは、2 行目を 3 行目にする。
        let end = if encoding == "utf-8" { 9 } else { 5 };
        client.did_change(
            &path,
            &json!([change(0, 2, end, "b\n"), change(2, 13, 17, "x")]),
        );
        assert_eq!(refreshed(&mut client, &path), 1, "{encoding}");
        // もう知っているものは、読み直さない。
        client.did_change(&path, &json!([change(0, 0, 0, "# ")]));
        client.did_change(&path, &json!([{"text": "source ./lib/../lib/x"}]));
        assert_eq!(refreshed(&mut client, &path), 0);
        client.finish();
    }
}

/// 絵文字の片側だけを差し替える編集で、JavaScript のエディターは、対のないサロゲートを送る。
#[test]
fn halves_of_surrogate_pairs_are_joined() {
    let root = project("halves", &[("a.sh", ""), ("lib/😁", "y=1\n")]);
    let path = root.join("a.sh");
    let mut client = Client::open(&root, &refreshing());
    client.did_open(&path, "source ./lib/😀");
    assert_eq!(refreshed(&mut client, &path), 1);
    let mut replace = |start: u32, end: u32, text: &str| {
        client.write(&format!(
            r#"{{"jsonrpc":"2.0","method":"textDocument/didChange","params":{{"textDocument":{{"uri":"{}","version":2}},"contentChanges":[{{"range":{{"start":{{"line":0,"character":{start}}},"end":{{"line":0,"character":{end}}}}},"text":"{text}"}}]}}}}"#,
            uri(&path)
        ));
        refreshed(&mut client, &path)
    };
    assert_eq!(replace(14, 15, ""), 0);
    assert_eq!(replace(14, 14, r"\ude01"), 1);
}

#[test]
fn indexing_is_reported_only_when_it_can_be_shown() {
    let root = project("progress", &[("a.sh", "")]);
    let path = root.join("a.sh");
    let declared = json!({"window": {"workDoneProgress": true}});
    let mut client = Client::open(&root, &declared);
    ready(&mut client, &path);
    let asked = client.others.remove(0);
    assert_eq!(asked["method"], "window/workDoneProgress/create");
    answer(&mut client, &asked["id"], Value::Null);
    ready(&mut client, &path);
    let kinds = client.others.iter();
    let kinds: Vec<_> = kinds.map(|sent| &sent["params"]["value"]["kind"]).collect();
    assert_eq!(kinds, ["begin", "end"]);
}

#[test]
fn changes_of_files_are_asked_for_when_the_client_registers_them() {
    let root = project("watch", &[("a.sh", "")]);
    let path = root.join("a.sh");
    let declared = json!({"workspace": {"didChangeWatchedFiles": {"dynamicRegistration": true}}});
    let mut client = Client::open(&root, &declared);
    ready(&mut client, &path);
    assert_eq!(client.others.len(), 1, "{:?}", client.others);
    let sent = &client.others[0];
    assert_eq!(sent["method"], "client/registerCapability");
    let registration = &sent["params"]["registrations"][0];
    assert_eq!(registration["method"], "workspace/didChangeWatchedFiles");
    let watchers = registration["registerOptions"]["watchers"].as_array();
    let globs = watchers.unwrap().iter();
    let globs: Vec<_> = globs.map(|one| one["globPattern"].to_string()).collect();
    assert!(globs[0].contains("sh,bash") && globs[1].contains(".shellcheckrc"));

    let mut client = Client::open(&root, &json!({}));
    ready(&mut client, &path);
    assert!(client.others.is_empty(), "{:?}", client.others);
}

/// 環境変数、`initializationOptions`、相手の設定の順に、後のものを使う。
#[test]
fn settings_are_taken_from_three_places() {
    let root = project("settings", &[("a.sh", "")]);
    let path = root.join("a.sh");
    let environment = [("GLOB_PATTERN", "environment/*.sh")];
    let start = |options: Value, asks: bool| {
        let mut client = Client::start_with(&environment);
        let params = json!({
            "processId": null, "rootUri": uri(&root), "initializationOptions": options,
            "capabilities": {"workspace": {
                "configuration": asks,
                "didChangeConfiguration": {"dynamicRegistration": true},
                "didChangeWatchedFiles": {"dynamicRegistration": true},
            }},
        });
        client.request("initialize", &params);
        client.notify("initialized", &json!({}));
        client
    };
    let mut client = start(Value::Null, false);
    ready(&mut client, &path);
    assert_eq!(watched_globs(&mut client), ["environment/*.sh"]);
    let is_for_settings = |sent: &Value| {
        sent["params"]["registrations"][0]["method"] == "workspace/didChangeConfiguration"
    };
    assert!(!client.others.iter().any(is_for_settings));
    // ほかの項目だけなら、環境変数のまま。
    let mut client = start(json!({"shellcheckPath": ""}), false);
    ready(&mut client, &path);
    assert_eq!(watched_globs(&mut client), ["environment/*.sh"]);
    // 読めないものは、すべて使わない。
    let options = json!({"globPattern": "options/*.sh", "shellcheckPath": 1});
    let mut client = start(options, false);
    ready(&mut client, &path);
    assert_eq!(watched_globs(&mut client), ["environment/*.sh"]);
    assert!(client.finish().contains("ignored `initializationOptions`"));

    let mut client = start(json!({"globPattern": "options/*.sh"}), true);
    let id = asked_for_settings(&mut client);
    answer(&mut client, &id, json!([{"globPattern": "client/*.sh"}]));
    ready(&mut client, &path);
    assert!(client.others.iter().any(is_for_settings));
    let globs = watched_globs(&mut client);
    assert_eq!(
        globs,
        [json!("options/*.sh"), Value::Null, json!("client/*.sh")]
    );

    // 続けて変われば、最後に尋ねたものの答えを使う。
    let change = json!({"settings": null});
    client.notify("workspace/didChangeConfiguration", &change);
    let old = asked_for_settings(&mut client);
    client.notify("workspace/didChangeConfiguration", &change);
    let new = asked_for_settings(&mut client);
    answer(&mut client, &old, json!([{"globPattern": "old/*.sh"}]));
    answer(&mut client, &new, json!([{"globPattern": "new/*.sh"}]));
    ready(&mut client, &path);
    assert_eq!(watched_globs(&mut client), [Value::Null, json!("new/*.sh")]);

    // 設定がないか、読めないか、断られたら、前のまま。
    let unusable = [json!([null]), json!([{"globPattern": 1}]), json!(null)];
    for result in unusable {
        client.notify("workspace/didChangeConfiguration", &change);
        let id = asked_for_settings(&mut client);
        answer(&mut client, &id, result);
    }
    client.notify("workspace/didChangeConfiguration", &change);
    let id = asked_for_settings(&mut client);
    let refused = json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32603, "message": "no"}});
    client.write(&refused.to_string());
    ready(&mut client, &path);
    assert_eq!(watched_globs(&mut client), [Value::Null; 0]);

    // 書かれていない項目は、既定値に戻る。既定の glob は、LSP の書き方では頼めない。
    client.notify("workspace/didChangeConfiguration", &change);
    let id = asked_for_settings(&mut client);
    answer(&mut client, &id, json!([{}]));
    ready(&mut client, &path);
    assert_eq!(watched_globs(&mut client), [Value::Null]);
    let errors = client.finish();
    for expected in ["ignored the settings", "cannot get the settings: no"] {
        assert!(errors.contains(expected), "{errors}");
    }
}

/// 尋ねられない相手の設定は、知らせに書かれたものを使う。
#[test]
fn settings_are_taken_from_the_notice_when_they_cannot_be_asked_for() {
    let root = project("told", &[("a.sh", "")]);
    let path = root.join("a.sh");
    let declared = json!({"workspace": {"didChangeWatchedFiles": {"dynamicRegistration": true}}});
    let mut client = Client::open(&root, &declared);
    let mut told = |settings: Value| {
        let params = json!({"settings": settings});
        client.notify("workspace/didChangeConfiguration", &params);
        ready(&mut client, &path);
        watched_globs(&mut client)
    };
    let expected = ["told/*.sh"];
    assert_eq!(
        told(json!({"bashIde": {"globPattern": "told/*.sh"}})),
        expected
    );
    for nothing in [
        json!({}),
        json!(null),
        json!({"other": {"globPattern": "x"}}),
    ] {
        assert_eq!(told(nothing), [Value::Null; 0]);
    }
}

/// 設定で、裏で読むファイルが変わるか、診断が変わりうるときだけ、尋ね直すように頼む。
#[test]
fn changed_settings_refresh_the_diagnostics() {
    let root = project("settings_refresh", &[("a.sh", "")]);
    let path = root.join("a.sh");
    let mut client = Client::open(&root, &refreshing());
    assert_eq!(refreshed(&mut client, &path), 1);
    let mut told = |settings: Value| {
        let params = json!({"settings": {"bashIde": settings}});
        client.notify("workspace/didChangeConfiguration", &params);
        let mut count = 0;
        // 応えるたびに、待つ間の変更の分が届くことがある。
        loop {
            match refreshed(&mut client, &path) {
                0 => return count,
                more => count += more,
            }
        }
    };
    assert_eq!(told(json!({"shellcheckPath": ""})), 1);
    assert_eq!(told(json!({"shellcheckPath": ""})), 0);
    assert!((1..=2).contains(&told(json!({"globPattern": "*"}))));
}

/// 設定を答えない相手にも答え、後から届いた設定も使う。
#[test]
fn settings_that_come_late_do_not_stop_the_answers() {
    let (mut client, path) = waiting("late_settings");
    ready(&mut client, &path);
    let id = asked_for_settings(&mut client);
    answer(&mut client, &id, json!([{"logLevel": "error"}]));
    ready(&mut client, &path);
    // 届いた設定の段階では、もう書かない。
    client.write("{");
    let errors = client.finish();
    assert!(errors.contains("has not answered"), "{errors}");
    assert!(!errors.contains("unreadable"), "{errors}");
}

/// 保存していない文書と、作業フォルダーの足し引き。
#[test]
fn documents_and_folders_come_and_go() {
    let root = project("folders", &[("a/a.sh", "a=1\n"), ("b/b.sh", "b=1\n")]);
    let mut declared = refreshing();
    declared["workspace"]["workspaceFolders"] = json!(true);
    let mut client = Client::open(&root.join("a"), &declared);
    let path = root.join("a/a.sh");
    assert_eq!(refreshed(&mut client, &path), 1);
    let unsaved = Path::new("untitled:Untitled-1");
    client.did_open(unsaved, "source ./b.sh\n");
    assert_eq!(refreshed(&mut client, unsaved), 0);
    let folder = |name: &str| json!({"uri": uri(&root.join(name)), "name": name});
    let mut change = |added: &[Value], removed: &[Value]| {
        client.notify(
            "workspace/didChangeWorkspaceFolders",
            &json!({"event": {"added": added, "removed": removed}}),
        );
        refreshed(&mut client, unsaved)
    };
    assert_eq!(change(&[folder("b")], &[folder("a")]), 1);
    // もうあるものを足しても、読み直さない。
    assert_eq!(change(&[folder("b")], &[folder("c")]), 0);
    client.did_close(unsaved);
    client.finish();
}

/// 読めるパスにならない URI でも、答える。
#[test]
fn documents_without_a_place_on_the_disk_are_answered() {
    let root = project("places", &[]);
    let mut client = Client::open(&root, &json!({}));
    for path in ["file://host/a.sh", "untitled:x", "git:/p/a.sh"] {
        let path = Path::new(path);
        let hover = client.request("textDocument/hover", &at(path, 0, 0));
        assert_eq!(hover, Value::Null);
        client.did_open(path, "a=1\n");
        ready(&mut client, path);
    }
    client.finish();
}
