//! `.editorconfig` の読み取り。[EditorConfig の仕様](https://spec.editorconfig.org/)に沿う。
//!
//! 節の glob は、設定の glob（[`crate::glob`]）と書き方が違うので、別に読む。`**` はどこに書いても `/` を越え、
//! `{1..9}` は数に当たり、`{a}` と `@(…)` はただの文字になる。
//!
//! 合いうる位置の集まりを進めるので、どう書いても、パターンとパスの長さの積ほどの時間で終わる。

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::{Component, Path};

use crate::project;

/// 読む大きさの上限。閉じない `{` の並ぶ節では、1 MB に 1 秒かかる。
const MAX_FILE: usize = 128 << 10;

/// 節の名前の長さの上限。仕様は、4096 文字までを受け付けるように求める。
const MAX_GLOB: usize = 4096;

/// `{…}` の入れ子の深さの上限。超えたものは、文字として読む。
const MAX_DEPTH: usize = 16;

/// ファイルに当たる項目。名前は小文字で、値は書かれたまま。
pub type Properties = BTreeMap<String, String>;

/// 絶対パス `path` のファイルの項目。上のディレクトリの `.editorconfig` も、`root = true` のものまで見る。
#[must_use]
pub fn properties(path: &Path) -> Properties {
    let mut files = Vec::new();
    for directory in path.ancestors().skip(1) {
        let Some(text) = project::read(&directory.join(".editorconfig")) else {
            continue;
        };
        if text.len() > MAX_FILE {
            continue;
        }
        let file = File::parse(&text);
        let is_root = file.is_root;
        files.push((directory, file));
        if is_root {
            break;
        }
    }
    // 近いものほど後に当て、遠いものの値を置き換える。
    let mut found = Properties::new();
    for (directory, file) in files.iter().rev() {
        if let Ok(inner) = path.strip_prefix(directory) {
            file.apply(&with_slashes(inner), &mut found);
        }
    }
    found
}

fn with_slashes(path: &Path) -> String {
    let names = path.components().map(Component::as_os_str);
    let names: Vec<_> = names.map(OsStr::to_string_lossy).collect();
    names.join("/")
}

/// 1 つの `.editorconfig`。
#[derive(Debug, Default)]
pub struct File {
    /// 上のディレクトリを見ない。
    pub is_root: bool,
    sections: Vec<Section>,
}

#[derive(Debug)]
struct Section {
    /// 長すぎる名前なら `None`。どのファイルにも当たらない。
    glob: Option<Glob>,
    pairs: Vec<(String, String)>,
}

impl File {
    #[must_use]
    pub fn parse(text: &str) -> Self {
        let mut file = Self::default();
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with(['#', ';']) {
                continue;
            }
            let name = line.strip_prefix('[');
            if let Some(name) = name.and_then(|name| name.strip_suffix(']')) {
                let is_short = name.len() <= MAX_GLOB;
                file.sections.push(Section {
                    glob: is_short.then(|| Glob::new(name)),
                    pairs: Vec::new(),
                });
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim().to_lowercase();
            let value = value.trim();
            match file.sections.last_mut() {
                Some(section) => section.pairs.push((key, value.to_owned())),
                // 初めの節の前だけで効く。
                None if key == "root" => file.is_root = value.eq_ignore_ascii_case("true"),
                None => {}
            }
        }
        file
    }

    /// このディレクトリからの、`/` で区切ったパス `path` に当たる項目を、`found` に重ねる。
    pub fn apply(&self, path: &str, found: &mut Properties) {
        for section in &self.sections {
            if !section.glob.as_ref().is_some_and(|glob| glob.matches(path)) {
                continue;
            }
            for (key, value) in &section.pairs {
                if value.eq_ignore_ascii_case("unset") {
                    found.remove(key);
                } else {
                    found.insert(key.clone(), value.clone());
                }
            }
        }
    }
}

/// 節の名前。
#[derive(Debug)]
struct Glob(Vec<Token>);

#[derive(Debug)]
enum Token {
    Character(char),
    /// `/` でない 1 文字。
    Any,
    /// `/` を含まない、0 文字以上。
    Star,
    /// `**`。0 文字以上。
    Everything,
    /// `/` に挟まれた `**` と、その前の `/`。`a/**/b` は、`a/b` にも当たる。
    Directories,
    Class {
        is_negated: bool,
        ranges: Vec<(char, char)>,
    },
    /// `{1..9}`。
    Number(i64, i64),
    Choice(Vec<Vec<Token>>),
}

impl Glob {
    fn new(name: &str) -> Self {
        // `/` があれば `.editorconfig` のディレクトリから、なければ、どこかにある名前。
        let anchored = match name.strip_prefix('/') {
            Some(_) => name.to_owned(),
            None if name.contains('/') => format!("/{name}"),
            None if name.is_empty() => return Self(Vec::new()),
            None => format!("/**/{name}"),
        };
        let pattern: Vec<char> = anchored.chars().collect();
        Self(parse(&pattern, 0))
    }

    fn matches(&self, path: &str) -> bool {
        let path: Vec<char> = "/".chars().chain(path.chars()).collect();
        let mut starts = vec![false; path.len() + 1];
        starts[0] = true;
        advance(&self.0, &path, starts)[path.len()]
    }
}

/// `starts` のどれかから `tokens` に当たった後の位置。
fn advance(tokens: &[Token], path: &[char], starts: Vec<bool>) -> Vec<bool> {
    let mut places = starts;
    for token in tokens {
        if !places.contains(&true) {
            break;
        }
        places = step(token, path, &places);
    }
    places
}

fn step(token: &Token, path: &[char], starts: &[bool]) -> Vec<bool> {
    let mut found = vec![false; starts.len()];
    let mut one = |accepts: &dyn Fn(char) -> bool| {
        for (at, letter) in path.iter().enumerate() {
            found[at + 1] = starts[at] && accepts(*letter);
        }
    };
    match token {
        Token::Character(expected) => one(&|letter| letter == *expected),
        Token::Any => one(&|letter| letter != '/'),
        Token::Class { is_negated, ranges } => one(&|letter| {
            let mut ranges = ranges.iter();
            let is_in = ranges.any(|(from, to)| (*from..=*to).contains(&letter));
            letter != '/' && is_in != *is_negated
        }),
        Token::Star | Token::Everything => {
            let crosses = matches!(token, Token::Everything);
            let mut is_open = false;
            for at in 0..starts.len() {
                let continues = at > 0 && (crosses || path[at - 1] != '/');
                is_open = starts[at] || (is_open && continues);
                found[at] = is_open;
            }
        }
        Token::Directories => {
            let mut is_open = false;
            for at in 0..starts.len() {
                found[at] = starts[at] || is_open;
                is_open |= starts[at] && path.get(at) == Some(&'/');
            }
        }
        Token::Number(from, to) => {
            for start in (0..path.len()).filter(|at| starts[*at]) {
                for end in number_ends(&path[start..], *from, *to) {
                    found[start + end] = true;
                }
            }
        }
        Token::Choice(choices) => {
            for tokens in choices {
                let ends = advance(tokens, path, starts.to_vec());
                for (place, end) in found.iter_mut().zip(ends) {
                    *place |= end;
                }
            }
        }
    }
    found
}

/// `path` の初めの、`from` から `to` までの整数の長さ。`01` のように書いたものには当たらない。
fn number_ends(path: &[char], from: i64, to: i64) -> Vec<usize> {
    let mut written = String::new();
    let mut ends = Vec::new();
    for (at, letter) in path.iter().enumerate() {
        let is_sign = at == 0 && matches!(letter, '+' | '-');
        let digits = written.trim_start_matches(['+', '-']);
        if !is_sign && (!letter.is_ascii_digit() || digits == "0") {
            break;
        }
        written.push(*letter);
        match written.parse::<i64>() {
            Ok(number) if (from..=to).contains(&number) => ends.push(at + 1),
            Ok(_) => {}
            Err(_) if is_sign => {}
            // 大きすぎる。
            Err(_) => break,
        }
    }
    ends
}

fn parse(pattern: &[char], depth: usize) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut at = 0;
    while let Some(letter) = pattern.get(at) {
        let rest = &pattern[at..];
        let read = match (letter, rest.get(1)) {
            ('\\', Some(next)) => Some((Token::Character(*next), 2)),
            ('/', _) if rest.starts_with(&['/', '*', '*', '/']) => Some((Token::Directories, 3)),
            ('*', Some('*')) => {
                let stars = rest.iter().take_while(|letter| **letter == '*').count();
                Some((Token::Everything, stars))
            }
            ('*', _) => Some((Token::Star, 1)),
            ('?', _) => Some((Token::Any, 1)),
            ('[', _) => class(rest),
            ('{', _) if depth < MAX_DEPTH => braces(rest, depth),
            _ => None,
        };
        let (token, length) = read.unwrap_or((Token::Character(*letter), 1));
        tokens.push(token);
        at += length;
    }
    tokens
}

/// `{a,b}` か `{1..9}`。閉じていないか、`{a}` のように選べなければ `None`。
fn braces(pattern: &[char], depth: usize) -> Option<(Token, usize)> {
    let mut open = 0_usize;
    let mut parts = Vec::new();
    let mut start = 1;
    let mut at = 0;
    loop {
        match pattern.get(at)? {
            '\\' => at += 1,
            '{' => open += 1,
            '}' if open == 1 => break,
            '}' => open -= 1,
            ',' if open == 1 => {
                parts.push(&pattern[start..at]);
                start = at + 1;
            }
            _ => {}
        }
        at += 1;
    }
    let last = &pattern[start..at];
    let token = if parts.is_empty() {
        let written: String = last.iter().collect();
        let (from, to) = written.split_once("..")?;
        let (from, to) = (from.parse::<i64>().ok()?, to.parse::<i64>().ok()?);
        Token::Number(from.min(to), from.max(to))
    } else {
        parts.push(last);
        let choices = parts.into_iter().map(|part| parse(part, depth + 1));
        Token::Choice(choices.collect())
    };
    Some((token, at + 1))
}

/// `[a-z]`・`[!a]`。閉じていないか、`/` を含めば `None`。
fn class(pattern: &[char]) -> Option<(Token, usize)> {
    let is_negated = pattern.get(1) == Some(&'!');
    let first = if is_negated { 2 } else { 1 };
    // 文字と、読んだ長さ。
    let letter = |at: usize| match pattern.get(at)? {
        '/' => None,
        '\\' => pattern.get(at + 1).map(|letter| (*letter, 2)),
        letter => Some((*letter, 1)),
    };
    let mut ranges = Vec::new();
    let mut at = first;
    loop {
        if pattern.get(at) == Some(&']') && at > first {
            return Some((Token::Class { is_negated, ranges }, at + 1));
        }
        let (from, length) = letter(at)?;
        at += length;
        let is_range = pattern.get(at) == Some(&'-') && pattern.get(at + 1) != Some(&']');
        if is_range {
            let (to, length) = letter(at + 1)?;
            ranges.push((from, to));
            at += 1 + length;
        } else {
            ranges.push((from, from));
        }
    }
}
