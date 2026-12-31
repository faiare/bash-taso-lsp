// Ported from bash-language-server (MIT, Copyright (c) 2018 Mads Hartmann): server/src/server.ts, server/src/analyser.ts @ e80ae931e3c85188594d8c2600036d62d3dec245
//! 宣言を見せる文。ホバーと補完で使う。

use std::path::{Component, Path, PathBuf};

use crate::declarations::SymbolKind;
use crate::origin::{Origin, Visible};
use crate::syntax::Tree;

/// 行 `line` のすぐ上に続くコメント。`#` と、その後ろの空白 1 つを除く。
#[must_use]
pub fn comment_above(tree: &Tree, line: u32) -> Option<String> {
    comment_between(tree, line, |_| false)
}

/// [`comment_above`] の、`stops` に当たる行より下だけ。
pub(crate) fn comment_between(
    tree: &Tree,
    line: u32,
    stops: impl Fn(u32) -> bool,
) -> Option<String> {
    let line_at = |line: u32| {
        let start = tree.line_start(line) as usize;
        let end = tree.line_start(line + 1) as usize;
        tree.source.get(start..end).unwrap_or_default()
    };
    let comment = |line: u32| {
        let text = line_at(line).trim_start().strip_prefix('#')?;
        let text = text.strip_prefix(char::is_whitespace).unwrap_or(text);
        Some(text.trim_end())
    };
    let above = (0..line).rev().take_while(|line| !stops(*line));
    let above = above.map_while(comment);
    let mut lines: Vec<&str> = above.collect();
    lines.reverse();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// 宣言 `visible` の説明。`markdown` でなければ、飾らない文字列。
#[must_use]
pub fn describe(origin: &Origin, visible: &Visible, markdown: bool) -> String {
    let symbol = &visible.symbol;
    let kind = match symbol.kind {
        SymbolKind::Function => "Function",
        SymbolKind::Variable => "Variable",
    };
    let is_own = *visible.path == *origin.path;
    let place = if is_own {
        format!("on line {}", symbol.line + 1)
    } else {
        let directory = origin.path.parent().unwrap_or(Path::new(""));
        format!("in {}", shown(&relative(directory, &visible.path)))
    };
    let comment = if is_own {
        comment_above(origin.tree, symbol.line)
    } else {
        visible.comment.map(str::to_owned)
    };
    let name = &symbol.name;
    if !markdown {
        let comment = comment.map(|comment| format!("\n\n{comment}"));
        return format!(
            "{kind}: {name} - defined {place}{}",
            comment.unwrap_or_default()
        );
    }
    let comment = comment.map(|comment| format!("\n\n{}", fenced("txt", &comment)));
    let comment = comment.unwrap_or_default();
    let (name, place) = (escaped(name), escaped(&place));
    format!("{kind}: **{name}** - *defined {place}*{comment}")
}

/// `text` を囲む、Markdown のコードブロック。中に ``` があっても終わらない。
#[must_use]
pub fn fenced(language: &str, text: &str) -> String {
    let mut longest = 0;
    let mut run = 0;
    for letter in text.chars() {
        run = if letter == '`' { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    let fence = "`".repeat(3.max(longest + 1));
    format!("{fence}{language}\n{text}\n{fence}")
}

/// `text` を、Markdown の印として読まれないようにしたもの。
///
/// ファイルの名前には、どんな文字も使える。画像として読まれると、見ただけで外と通信する。
fn escaped(text: &str) -> String {
    let mut found = String::with_capacity(text.len());
    let mut before = None;
    let mut letters = text.chars().peekable();
    while let Some(letter) = letters.next() {
        let is_word = |letter: Option<char>| letter.is_some_and(char::is_alphanumeric);
        let is_special = match letter {
            // 語の中の `_` は、印にならない。
            '_' => !is_word(before) || !is_word(letters.peek().copied()),
            _ => "\\`*[]<>&~|".contains(letter),
        };
        if is_special {
            found.push('\\');
        }
        found.push(if letter.is_control() { ' ' } else { letter });
        before = Some(letter);
    }
    found
}

/// `directory` から見た `path`。
fn relative(directory: &Path, path: &Path) -> PathBuf {
    let (mut from, mut to) = (
        directory.components().peekable(),
        path.components().peekable(),
    );
    while from.peek().is_some() && from.peek() == to.peek() {
        from.next();
        to.next();
    }
    // Windows の、違うドライブ。
    if to.clone().any(|part| matches!(part, Component::Prefix(_))) {
        return path.into();
    }
    let up = from.map(|_| Component::ParentDir);
    up.chain(to).collect()
}

/// 区切りを `/` に揃えた、見せるためのパス。
fn shown(path: &Path) -> String {
    let path = path.to_string_lossy().replace('\0', "/");
    if cfg!(windows) {
        path.replace('\\', "/")
    } else {
        path
    }
}
