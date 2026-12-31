// Ported from bash-language-server (MIT, Copyright (c) 2018 Mads Hartmann): server/src/util/sh.ts @ e80ae931e3c85188594d8c2600036d62d3dec245
//! `help` と `man` による、コマンドの説明。

use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::external::Tools;
use crate::external::process::{Call, Failure, run};
use crate::log::log;

/// 控えておく語の数の上限。
const MAX_KEPT: usize = 128;

/// 説明の大きさの上限。長いもの（zshall）でも 2 MB ほど。
const MAX_OUTPUT: usize = 4 << 20;

/// 調べる語の長さの上限。
const MAX_WORD: usize = 255;

/// 説明を見せても役に立たない予約語。
const WORDS_WITHOUT_DOCUMENTATION: [&str; 6] = ["else", "fi", "then", "esac", "elif", "done"];

/// 名前がそのまま組み込みコマンドか予約語のときだけ、説明を出す。`help` だけでは、`ex` で `exec` の説明が出る。
const HELP: &str =
    r#"case "$(type -t -- "$1")" in builtin | keyword) builtin help -- "$1" ;; *) exit 1 ;; esac"#;

/// 調べた語の控え。見つからなかったことも控える。
#[derive(Default)]
pub struct Documentation(Mutex<Kept>);

#[derive(Default)]
struct Kept {
    found: HashMap<String, Option<Arc<str>>>,
    /// 古い順。
    order: VecDeque<String>,
}

impl Documentation {
    pub fn clear(&self) {
        *self.kept() = Kept::default();
    }

    fn get(&self, word: &str) -> Option<Option<Arc<str>>> {
        self.kept().found.get(word).cloned()
    }

    fn insert(&self, word: &str, found: Option<Arc<str>>) {
        let mut kept = self.kept();
        if kept.found.insert(word.into(), found).is_some() {
            return;
        }
        kept.order.push_back(word.into());
        if kept.order.len() > MAX_KEPT
            && let Some(oldest) = kept.order.pop_front()
        {
            kept.found.remove(&oldest);
        }
    }

    fn kept(&self) -> MutexGuard<'_, Kept> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// コマンドか予約語 `word` の、飾らない説明。`word` は、絶対パスでもよい。
///
/// 分からないか、取り消されたら `None`。
#[must_use]
pub fn documentation(tools: &Tools, word: &str, cancelled: &AtomicBool) -> Option<Arc<str>> {
    if WORDS_WITHOUT_DOCUMENTATION.contains(&word) {
        return None;
    }
    // 絶対パスは、必ず外部のコマンドを指す。
    let is_absolute = Path::new(word).is_absolute();
    let name = if is_absolute {
        Path::new(word).file_name()?.to_str()?
    } else {
        word
    };
    if name.is_empty() || name.len() > MAX_WORD || name.contains(is_blank) {
        return None;
    }
    if let Some(known) = tools.documentation.get(word) {
        return known;
    }
    let found = look_up(name, !is_absolute, cancelled).ok()?;
    let found = found.map(Arc::from);
    tools.documentation.insert(word, found.clone());
    found
}

fn is_blank(character: char) -> bool {
    character.is_whitespace() || character.is_control()
}

struct Cancelled;

fn look_up(name: &str, helps: bool, cancelled: &AtomicBool) -> Result<Option<String>, Cancelled> {
    if helps {
        // `-p` は、`BASH_ENV` のファイルと、環境変数で渡された関数を読まない。
        let call =
            Call::new("bash").arguments(["--noprofile", "--norc", "-p", "-c", HELP, "bash", name]);
        if let Some(text) = output(call, cancelled)? {
            return Ok(Some(text));
        }
    }
    if !is_page(name) {
        return Ok(None);
    }
    let call = Call::new("man").arguments(["-P", "cat", "--", name]);
    let text = output(call, cancelled)?;
    Ok(text.map(|text| without_margins(&text).to_owned()))
}

/// `man` に渡してよい名前か。`/` を含むものはファイルとして開かれ、`*` などは glob として読まれる。
fn is_page(name: &str) -> bool {
    !name.starts_with('-')
        && name
            .chars()
            .all(|character| character.is_alphanumeric() || "_.+-:@,".contains(character))
}

/// 正しく終わったときの、空でない出力。
fn output(mut call: Call, cancelled: &AtomicBool) -> Result<Option<String>, Cancelled> {
    call.max_output = MAX_OUTPUT;
    let program = call.program.clone();
    match run(call, cancelled) {
        Ok(finished) if finished.status.success() => {
            let text = plain(&String::from_utf8_lossy(&finished.output));
            let text = text.trim();
            Ok((!text.is_empty()).then(|| text.to_owned()))
        }
        // 説明がないだけなので、記録しない。
        Ok(_) | Err(Failure::NotFound) => Ok(None),
        Err(Failure::Cancelled) => Err(Cancelled),
        Err(cause) => {
            log!(
                Warning,
                "cannot read the documentation from {program:?}: {cause:?}"
            );
            Ok(None)
        }
    }
}

/// 重ね打ちと端末の制御を除き、タブを空白にしたもの。
///
/// `col -bx` は使わない。UTF-8 でないロケールでは、ASCII でない文字を壊す。
fn plain(text: &str) -> String {
    let mut found = String::with_capacity(text.len());
    let mut column = 0;
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '\n' => {
                found.push('\n');
                column = 0;
            }
            // 後から打ったほうを残す。
            '\u{8}' => {
                if column > 0 {
                    found.pop();
                    column -= 1;
                }
            }
            '\t' => {
                let width = 8 - column % 8;
                found.extend(std::iter::repeat_n(' ', width));
                column += width;
            }
            '\u{1b}' => match characters.next() {
                Some('[') => {
                    characters.find(|character| ('@'..='~').contains(character));
                }
                // リンクなど。BEL か `ESC \` で終わる。
                Some(']') => {
                    while let Some(character) = characters.next() {
                        if character == '\u{7}'
                            || character == '\u{1b}' && characters.next_if_eq(&'\\').is_some()
                        {
                            break;
                        }
                    }
                }
                _ => {}
            },
            character if character.is_control() => {}
            // man の改行しない空白。例のコマンドを写したときに、別の文字になる。
            '\u{a0}' => {
                found.push(' ');
                column += 1;
            }
            character => {
                found.push(character);
                column += 1;
            }
        }
    }
    found
}

/// man のページの、`NAME` の見出しから、最後の行（版と日付）の前まで。見出しがなければ、そのまま。
fn without_margins(page: &str) -> &str {
    let mut at = 0;
    let heading = page.split_inclusive('\n').find_map(|line| {
        let start = at;
        at += line.len();
        // `BASENAME(1)` のような、1 行目の名前とは区別する。
        (line.trim_end() == "NAME").then_some(start)
    });
    let Some((start, end)) = heading.zip(page.rfind('\n')) else {
        return page;
    };
    match page.get(start..end).map(str::trim_end) {
        Some(body) if !body.is_empty() => body,
        _ => page,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_margins_of_a_manual_are_removed() {
        for (page, expected) in [
            (
                "TOOL(1)  User Commands  TOOL(1)\n\nNAME\n    tool - do it\n\nSEE ALSO\n    other\n\ntool 8  2019  TOOL(1)",
                "NAME\n    tool - do it\n\nSEE ALSO\n    other",
            ),
            (
                "BASENAME(1)  Manual  BASENAME(1)\n\nPROLOG\n    x\nNAME\n    basename\nmacOS 14",
                "NAME\n    basename",
            ),
            ("no heading\nat all", "no heading\nat all"),
            ("NAME", "NAME"),
            ("head\nNAME", "head\nNAME"),
        ] {
            assert_eq!(without_margins(page), expected);
        }
    }

    #[test]
    fn terminal_marks_are_removed() {
        for (text, expected) in [
            ("N\u{8}NA\u{8}A _\u{8}é", "NA é"),
            ("\u{8}a\n\u{8}b", "a\nb"),
            ("ab\tc\n\td", "ab      c\n        d"),
            ("\u{1b}[1;31mred\u{1b}[0m\r", "red"),
            ("\u{1b}]8;;https://x\u{1b}\\link\u{1b}]8;;\u{7}!", "link!"),
            ("ls\u{a0}-l", "ls -l"),
            ("a\u{1b}", "a"),
            ("a\u{1b}[", "a"),
        ] {
            assert_eq!(plain(text), expected, "{text:?}");
        }
    }

    #[test]
    fn only_plain_names_reach_man() {
        for name in ["ls", "g++", "x86_64-gcc", "git.1", "コマンド"] {
            assert!(is_page(name), "{name}");
        }
        for name in [
            "-k", "a/b", "*", "l?", "[", "$(x)", "`x`", "a;b", "a\\b", "~",
        ] {
            assert!(!is_page(name), "{name}");
        }
    }

    #[test]
    fn old_words_are_forgotten() {
        let kept = Documentation::default();
        for number in 0..=MAX_KEPT {
            kept.insert(&number.to_string(), None);
            kept.insert(&number.to_string(), None);
        }
        assert_eq!(kept.get("0"), None);
        assert_eq!(kept.get("1"), Some(None));
        assert_eq!(kept.kept().found.len(), MAX_KEPT);
        kept.clear();
        assert_eq!(kept.get("1"), None);
    }
}
