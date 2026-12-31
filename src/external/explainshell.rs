// Ported from bash-language-server (MIT, Copyright (c) 2018 Mads Hartmann): server/src/analyser.ts @ e80ae931e3c85188594d8c2600036d62d3dec245
//! explainshell のサーバーへの問い合わせ。設定されたときだけ使う。

use std::sync::atomic::AtomicBool;
use std::time::Duration;

use serde_json::Value;

use super::process::{Call, run};

/// 尋ねるコマンドの大きさの上限。URL に入れて送る。
const MAX_COMMAND: usize = 4 << 10;

/// 答えの大きさの上限。
const MAX_ANSWER: usize = 4 << 20;

const MAX_SECONDS: u8 = 5;

/// `command` の、先頭から `offset` 文字めについての説明の HTML。なければ `None`。
///
/// # Errors
///
/// 尋ねられなかったか、答えを読めなかったとき。
pub fn explain(
    endpoint: &str,
    command: &str,
    offset: usize,
    cancelled: &AtomicBool,
) -> Result<Option<String>, String> {
    if command.len() > MAX_COMMAND {
        return Ok(None);
    }
    let mut call = Call::new("curl").arguments(arguments(endpoint)?);
    // 引数に書くと、`@` で始まるコマンドがファイルの名前として読まれ、ほかの利用者にも見える。
    call.input = command.into();
    call.timeout = Duration::from_secs(u64::from(MAX_SECONDS) + 1);
    call.max_output = MAX_ANSWER;
    let finished = run(call, cancelled).map_err(|cause| format!("cannot run curl: {cause:?}"))?;
    if !finished.status.success() {
        return Err(finished.errors.trim().to_owned());
    }
    let answer: Value = serde_json::from_slice(&finished.output)
        .map_err(|cause| format!("the answer is not JSON (redirects are not followed): {cause}"))?;
    Ok(help(&answer, offset).map(str::to_owned))
}

fn arguments(endpoint: &str) -> Result<Vec<String>, String> {
    let lower = endpoint.to_ascii_lowercase();
    let is_url = ["http://", "https://"].iter().any(|scheme| {
        lower
            .strip_prefix(scheme)
            .is_some_and(|rest| !rest.is_empty())
    });
    let is_odd = |character: char| character.is_whitespace() || character.is_control();
    if !is_url || endpoint.contains(is_odd) {
        return Err("the endpoint is not an http or https URL".into());
    }
    let url = format!("{}/explain", endpoint.trim_end_matches('/'));
    let seconds = MAX_SECONDS.to_string();
    let size = MAX_ANSWER.to_string();
    // `-q` は、利用者の設定ファイルを読まない。先頭でしか効かない。
    // `--location` は付けない。相手の書いた移動先に従うと、設定していない所や、利用者の機械の中の
    // サーバーに、コマンドを送ってしまう。
    let arguments = [
        "-q",
        "--silent",
        "--show-error",
        "--fail",
        "--globoff",
        "--proto",
        "=http,https",
        "--max-time",
        &seconds,
        "--max-filesize",
        &size,
        "-G",
        "--data-urlencode",
        "cmd@-",
        "--url",
        &url,
    ];
    Ok(arguments.map(Into::into).into())
}

/// 答えの形は 2 つある。説明が一致の中にあるものと、`helptext` を名前で引くもの。
fn help(answer: &Value, offset: usize) -> Option<&str> {
    let offset = offset as u64;
    let found = answer["matches"].as_array()?.iter().find(|found| {
        let end = |name: &str| found[name].as_u64();
        end("start").is_some_and(|start| start <= offset)
            && end("end").is_some_and(|end| offset < end)
    })?;
    if let Some(html) = found["helpHTML"].as_str() {
        return Some(html);
    }
    let class = found["helpclass"]
        .as_str()
        .filter(|class| !class.is_empty())?;
    let mut texts = answer["helptext"].as_array()?.iter();
    texts.find(|text| text[1] == class)?[0].as_str()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn both_forms_of_answers_are_read() {
        let mut answer = json!({
            "helptext": [["list", "help-0"], ["<b>-l</b> long", "help-1"]],
            "matches": [
                {"start": 0, "end": 2, "helpclass": "help-0"},
                {"start": 3, "end": 5, "helpclass": "help-1"},
            ],
        });
        assert_eq!(help(&answer, 0), Some("list"));
        assert_eq!(help(&answer, 2), None);
        assert_eq!(help(&answer, 3), Some("<b>-l</b> long"));
        assert_eq!(help(&answer, 5), None);
        answer["matches"][0]["helpHTML"] = json!("<p>Inline</p>");
        assert_eq!(help(&answer, 1), Some("<p>Inline</p>"));
        // ほかの一致の説明を借りない。
        answer["matches"] = json!([{"start": 0, "end": 2, "helpclass": "unknown"}]);
        assert_eq!(help(&answer, 0), None);
        for odd in [
            json!({}),
            json!([]),
            json!({"matches": [1, {"start": "0"}]}),
        ] {
            assert_eq!(help(&odd, 0), None);
        }
    }

    #[test]
    fn only_web_addresses_are_accepted() {
        for endpoint in [
            "http://localhost:5000",
            "https://example.com/a/",
            "HTTP://x",
        ] {
            assert!(arguments(endpoint).is_ok(), "{endpoint}");
        }
        for endpoint in [
            "-o/tmp/x",
            "localhost:8080",
            "file:///etc/passwd",
            "http://",
            "http://a b",
            "http://a\nb",
        ] {
            assert!(arguments(endpoint).is_err(), "{endpoint}");
        }
        let arguments = arguments("http://x/a//").unwrap();
        assert_eq!(arguments[0], "-q");
        assert_eq!(arguments.last().unwrap(), "http://x/a/explain");
    }
}
