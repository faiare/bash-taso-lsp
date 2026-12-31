// Ported from bash-language-server (MIT, Copyright (c) 2018 Mads Hartmann): server/src/shellcheck/directive.ts @ e80ae931e3c85188594d8c2600036d62d3dec245
//! ShellCheck のディレクティブ（`# shellcheck source=a.sh`）。
//!
//! `disable` に規則を足す編集は [`crate::actions`] にある。

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Directive<'a> {
    /// 規則の並び。`SC1000-SC1100` のような範囲も、書かれたまま。
    Disable(&'a str),
    Source(&'a str),
    SourcePath(&'a str),
}

/// コメント `comment` の中のディレクティブ。`#` から始まらないものは空。
pub fn parse(comment: &str) -> impl Iterator<Item = Directive<'_>> {
    let written = comment.strip_prefix('#').map(str::trim_start);
    let written = written.and_then(|text| text.strip_prefix("shellcheck"));
    let written = written.filter(|text| text.starts_with(char::is_whitespace));
    // 後ろのコメントは除く。
    let written = written.and_then(|text| text.split('#').next());
    let items = written.unwrap_or_default().split_whitespace();
    items.filter_map(|item| {
        let (name, value) = item.split_once('=')?;
        let value = value.split('=').next().filter(|value| !value.is_empty())?;
        Some(match name {
            "disable" => Directive::Disable(value),
            "source" => Directive::Source(value),
            "source-path" => Directive::SourcePath(value),
            _ => return None,
        })
    })
}

/// [`Directive::Disable`] の並び `rules` が、番号 `code` の規則を名指ししているか。
#[must_use]
pub fn disables(rules: &str, code: u32) -> bool {
    let number = |rule: &str| rule.strip_prefix("SC")?.parse::<u32>().ok();
    rules.split(',').any(|rule| match rule.split_once('-') {
        Some((first, last)) => {
            let range = number(first).zip(number(last));
            range.is_some_and(|(first, last)| (first..=last).contains(&code))
        }
        None => number(rule) == Some(code),
    })
}
