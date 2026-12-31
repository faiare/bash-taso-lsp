//! 機能ごとの決まり。相手の宣言した機能だけを使い、型では表せない決まりを守っているか。
//!
//! 型との照合は [`taso_lsp_testing::spec`] が、先に済ませる。

use serde_json::{Map, Value, json};
use taso_lsp_testing::spec::{
    Answered, Checked, at_path, ensure, includes, is_supported, list, position,
};

/// 相手の宣言した機能だけを使い、型では表せない決まりを守っているか。
pub fn check_use(answered: &Answered) -> Checked {
    let Answered {
        method,
        params,
        result,
        capabilities,
    } = *answered;
    let document = &capabilities["textDocument"];
    match method {
        "initialize" => check_announced(&result["capabilities"], capabilities),
        "textDocument/definition" => {
            let has_links = list(result).any(|link| link.get("targetUri").is_some());
            ensure(
                !has_links || document["definition"]["linkSupport"] == true,
                "LocationLink を受け取れない",
            )
        }
        "textDocument/hover" => {
            check_markup(&result["contents"], &document["hover"]["contentFormat"])
        }
        "textDocument/completion" => {
            let items = result.get("items").unwrap_or(result);
            let defaults = &document["completion"]["completionList"];
            for name in list(&json!(["itemDefaults", "applyKind"])) {
                let name = name.as_str().unwrap();
                let support = if name == "applyKind" {
                    "applyKindSupport"
                } else {
                    name
                };
                ensure(
                    result.get(name).is_none() || is_supported(defaults, support),
                    name,
                )?;
            }
            list(items).try_for_each(|item| {
                check_item(item, &document["completion"])?;
                check_replaced(item, &params["position"])
            })
        }
        "completionItem/resolve" => {
            // 相手が前から付けていたものは、サーバーのせいではない。
            if check_item(params, &document["completion"]).is_ok() {
                check_item(result, &document["completion"])?;
            }
            // 宣言がなければ、後から足せるのは `detail` と `documentation` だけ。
            let resolves = at_path(
                document,
                "completion.completionItem.resolveSupport.properties",
            );
            let resolves = if resolves.is_null() {
                &json!(["detail", "documentation"])
            } else {
                resolves
            };
            let (before, after) = (object(params), object(result));
            let mut names = before.keys().chain(after.keys());
            names.try_for_each(|name| {
                ensure(
                    before.get(name) == after.get(name) || includes(resolves, &json!(name)),
                    &format!("{name} は後から変えられない"),
                )
            })
        }
        "textDocument/diagnostic" => {
            ensure(
                result.get("relatedDocuments").is_none()
                    || document["diagnostic"]["relatedDocumentSupport"] == true,
                "relatedDocuments を受け取れない",
            )?;
            list(&result["items"]).try_for_each(|item| check_diagnostic(item, document))
        }
        "textDocument/codeAction" => {
            let edit = at_path(capabilities, "workspace.workspaceEdit");
            list(result).try_for_each(|action| check_action(action, params, document, edit))
        }
        "textDocument/documentSymbol" => check_symbols(result, &document["documentSymbol"]),
        "workspace/symbol" => {
            let support = at_path(capabilities, "workspace.symbol");
            let resolves = at_path(support, "resolveSupport.properties");
            list(result).try_for_each(|symbol| {
                ensure(
                    symbol["location"].get("range").is_some()
                        || includes(resolves, &json!("location.range")),
                    "範囲のない location を受け取れない",
                )?;
                check_symbol(symbol, support)
            })
        }
        "textDocument/formatting" => {
            check_apart(&list(result).collect::<Vec<_>>())?;
            // 仕様は範囲の外の編集を禁じないが、頼まれていない所は変えない。
            let within = |edit: &Value| match params.get("range") {
                Some(asked) => {
                    position(&asked["start"]) <= position(&edit["range"]["start"])
                        && position(&edit["range"]["end"]) <= position(&asked["end"])
                }
                None => true,
            };
            ensure(list(result).all(within), "頼まれた範囲の外を変えた")
        }
        "textDocument/rename" => {
            check_edit(result, at_path(capabilities, "workspace.workspaceEdit"))
        }
        _ => Ok(()),
    }
}

fn object(value: &Value) -> &Map<String, Value> {
    value.as_object().unwrap()
}

fn check_announced(announced: &Value, capabilities: &Value) -> Checked {
    let accepted = &capabilities["general"]["positionEncodings"];
    let encoding = &announced["positionEncoding"];
    ensure(
        encoding.is_null() || encoding == "utf-16" || includes(accepted, encoding),
        "相手の受け付けない positionEncoding",
    )?;
    ensure(
        !announced["renameProvider"].is_object()
            || at_path(capabilities, "textDocument.rename.prepareSupport") == true,
        "RenameOptions は prepareSupport のある相手だけ",
    )?;
    ensure(
        !announced["codeActionProvider"].is_object()
            || at_path(
                capabilities,
                "textDocument.codeAction.codeActionLiteralSupport",
            )
            .is_object(),
        "CodeActionOptions は codeActionLiteralSupport のある相手だけ",
    )?;
    ensure(
        announced["workspace"].get("workspaceFolders").is_none()
            || at_path(capabilities, "workspace.workspaceFolders") == true,
        "作業フォルダーを扱わない相手に、足し引きを知らせるように頼んだ",
    )
}

/// `accepted` は、相手の受け取れる形式。書いていないときの決まりは仕様にないので、装飾のない
/// `plaintext` だけを使うものとする。
fn check_markup(markup: &Value, accepted: &Value) -> Checked {
    match markup.get("kind") {
        Some(kind) => ensure(
            kind == "plaintext" || includes(accepted, kind),
            "受け取れない形式の説明",
        ),
        None => Ok(()),
    }
}

fn check_item(item: &Value, completion: &Value) -> Checked {
    let support = &completion["completionItem"];
    let kinds = &completion["completionItemKind"]["valueSet"];
    // `valueSet` のない相手は、`Text` から `Reference` までしか知らない。
    ensure(
        kinds.is_array() || item["kind"].as_u64().is_none_or(|kind| kind <= 18),
        "相手の知らない kind",
    )?;
    ensure(
        item["insertTextFormat"] != 2 || support["snippetSupport"] == true,
        "スニペットを受け取れない",
    )?;
    ensure(
        item["textEdit"].get("insert").is_none() || support["insertReplaceSupport"] == true,
        "InsertReplaceEdit を受け取れない",
    )?;
    for (name, needed) in [
        ("commitCharacters", "commitCharactersSupport"),
        ("deprecated", "deprecatedSupport"),
        ("preselect", "preselectSupport"),
        ("tags", "tagSupport"),
        ("insertTextMode", "insertTextModeSupport"),
        ("labelDetails", "labelDetailsSupport"),
    ] {
        ensure(
            item.get(name).is_none() || is_supported(support, needed),
            &format!("相手が {needed} を宣言していない"),
        )?;
    }
    check_markup(&item["documentation"], &support["documentationFormat"])?;
    // 主な編集とも、互いにも重ならない。
    let mut edits: Vec<&Value> = list(&item["additionalTextEdits"]).collect();
    edits.extend(
        item.get("textEdit")
            .filter(|edit| edit.get("range").is_some()),
    );
    check_apart(&edits)?;
    let mut starts: Vec<_> = edits
        .iter()
        .map(|edit| position(&edit["range"]["start"]))
        .collect();
    starts.sort_unstable();
    ensure(
        starts.windows(2).all(|pair| pair[0] != pair[1]),
        "候補の編集が同じ位置から始まる",
    )
}

/// 置き換える範囲は 1 行で、尋ねた位置を含む。
fn check_replaced(item: &Value, asked: &Value) -> Checked {
    let edit = &item["textEdit"];
    for range in ["range", "insert", "replace"].map(|name| &edit[name]) {
        let (start, end, asked) = (
            position(&range["start"]),
            position(&range["end"]),
            position(asked),
        );
        ensure(
            range.is_null() || (start.0 == end.0 && start <= asked && asked <= end),
            "textEdit が 1 行でないか、尋ねた位置を含まない",
        )?;
    }
    Ok(())
}

fn check_symbols(symbols: &Value, support: &Value) -> Checked {
    // `DocumentSymbol` だけが持つ項目。
    let is_nested = |symbol: &Value| symbol.get("selectionRange").is_some();
    ensure(
        support["hierarchicalDocumentSymbolSupport"] == true || !list(symbols).any(is_nested),
        "DocumentSymbol を受け取れない",
    )?;
    list(symbols).try_for_each(|symbol| {
        check_symbol(symbol, support)?;
        if is_nested(symbol) {
            let (whole, name) = (&symbol["range"], &symbol["selectionRange"]);
            ensure(
                position(&whole["start"]) <= position(&name["start"])
                    && position(&name["end"]) <= position(&whole["end"]),
                "selectionRange が range の外にある",
            )?;
        }
        check_symbols(&symbol["children"], support)
    })
}

fn check_symbol(symbol: &Value, support: &Value) -> Checked {
    let kinds = &support["symbolKind"]["valueSet"];
    // `valueSet` のない相手は、`File` から `Array` までしか知らない。
    ensure(
        kinds.is_array() || symbol["kind"].as_u64().is_some_and(|kind| kind <= 18),
        "相手の知らない kind",
    )?;
    ensure(
        symbol.get("tags").is_none() || is_supported(support, "tagSupport"),
        "tags を受け取れない",
    )?;
    ensure(
        !symbol["name"].as_str().unwrap().trim().is_empty(),
        "名前が空",
    )
}

fn check_diagnostic(diagnostic: &Value, document: &Value) -> Checked {
    // 3.17 には `diagnostic` の下の宣言がなく、`publishDiagnostics` の下だけにある。
    let is_declared = |name: &str| {
        ["diagnostic", "publishDiagnostics"]
            .iter()
            .any(|feature| is_supported(&document[*feature], name))
    };
    for (name, needed) in [
        ("tags", "tagSupport"),
        ("relatedInformation", "relatedInformation"),
        ("codeDescription", "codeDescriptionSupport"),
        ("data", "dataSupport"),
    ] {
        ensure(
            diagnostic.get(name).is_none() || is_declared(needed),
            &format!("相手が {needed} を宣言していない"),
        )?;
    }
    ensure(
        diagnostic["message"].is_string() || document["diagnostic"]["markupMessageSupport"] == true,
        "文字列でない message を受け取れない",
    )
}

/// `edit` は、相手の受け取れる編集。
fn check_action(action: &Value, params: &Value, document: &Value, edit: &Value) -> Checked {
    let support = &document["codeAction"];
    let context = &params["context"];
    let is_command = action["command"].is_string();
    ensure(
        is_command || support["codeActionLiteralSupport"].is_object(),
        "Command のほかを受け取れない",
    )?;
    for (name, declared) in [
        ("isPreferred", "isPreferredSupport"),
        ("disabled", "disabledSupport"),
        ("data", "dataSupport"),
        ("tags", "tagSupport"),
    ] {
        ensure(
            action.get(name).is_none() || is_supported(support, declared),
            &format!("{name} を受け取れない"),
        )?;
    }
    // 種類は `.` で区切った階層で、上のものは下のものを含む。
    let kind = action["kind"].as_str().unwrap_or_default();
    let is_wanted = |only: &Value| {
        let only = only.as_str().unwrap_or_default();
        only.is_empty() || kind == only || kind.starts_with(&format!("{only}."))
    };
    ensure(
        context["only"].is_null() || list(&context["only"]).any(is_wanted),
        "求められていない種類",
    )?;
    ensure(
        list(&action["diagnostics"]).all(|fixed| includes(&context["diagnostics"], fixed)),
        "相手の知らない誤りを直すとした",
    )?;
    check_edit(&action["edit"], edit)
}

fn check_edit(edit: &Value, support: &Value) -> Checked {
    ensure(
        edit.get("changes").is_none() || edit.get("documentChanges").is_none(),
        "changes と documentChanges の両方がある",
    )?;
    ensure(
        edit.get("documentChanges").is_none() || support["documentChanges"] == true,
        "documentChanges を受け取れない",
    )?;
    ensure(
        edit.get("changeAnnotations").is_none() || is_supported(support, "changeAnnotationSupport"),
        "changeAnnotations を受け取れない",
    )?;
    let changes = edit["changes"].as_object().into_iter().flatten();
    for (_, edits) in changes {
        check_apart(&list(edits).collect::<Vec<_>>())?;
    }
    for change in list(&edit["documentChanges"]) {
        if let Some(kind) = change.get("kind") {
            ensure(
                includes(&support["resourceOperations"], kind),
                "ファイルの操作を受け取れない",
            )?;
        }
        let edits: Vec<&Value> = list(&change["edits"]).collect();
        ensure(
            support["snippetEditSupport"] == true
                || edits.iter().all(|edit| edit.get("snippet").is_none()),
            "SnippetTextEdit を受け取れない",
        )?;
        check_apart(&edits)?;
    }
    Ok(())
}

/// 編集の範囲が重ならないか。同じ位置への挿入は重なりではない。
fn check_apart(edits: &[&Value]) -> Checked {
    let ends = |edit: &&Value| {
        let range = &edit["range"];
        (position(&range["start"]), position(&range["end"]))
    };
    let mut ranges: Vec<_> = edits.iter().map(ends).collect();
    ranges.sort_unstable();
    ensure(
        ranges.windows(2).all(|pair| pair[0].1 <= pair[1].0),
        "編集の範囲が重なっている",
    )
}
