//! 実行ファイルとの話し始めから終わりまで。
//!
//! 機能ごとの答えの中身は、`tests/<機能>.rs` で確かめる。

use serde_json::json;

use client::{Client, project};

#[allow(dead_code, reason = "一部の項目だけを使う")]
mod client;

#[test]
fn every_feature_is_announced() {
    let root = project("announced", &[("a.sh", "a=1\n")]);
    let mut client = Client::start();
    let result = client.initialize(&root, &json!({}));
    let capabilities = &result["capabilities"];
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
        assert!(!capabilities[provider].is_null(), "{provider}");
    }
}
