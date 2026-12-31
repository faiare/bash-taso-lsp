//! ファイルの glob。本家の使う fast-glob の書き方のうち、設定に書かれうるもの。
//!
//! `*`・`?`・`[…]`・`{a,b}`・`**` と、`@(…)`・`?(…)`・`*(…)`・`+(…)`・`!(…)`。`/` は `**` だけが越える。
//!
//! 合いうる位置の集まりを進めるので、どう書いても、長さの 2 乗ほどの時間で終わる。

use std::collections::BTreeSet;

/// 入れ子の深さの上限。超えたものは、文字として読む。
const MAX_DEPTH: usize = 16;

#[derive(Clone, Debug)]
pub struct Glob {
    pattern: Vec<Token>,
    /// `*` などが、名前の初めの `.` にも当たる。
    matches_dots: bool,
}

#[derive(Clone, Debug)]
enum Token {
    Character(char),
    /// `/` でない 1 文字。
    Any,
    /// `/` を含まない、0 文字以上。
    Star,
    /// `**/`。0 個以上のディレクトリ。
    Directories,
    /// 終わりの `**`。残りのすべて。
    Rest,
    Class {
        is_negated: bool,
        ranges: Vec<(char, char)>,
    },
    Group(Repeat, Vec<Vec<Token>>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Repeat {
    Once,
    Optional,
    Any,
    Many,
    /// どれにも当たらない、`/` を含まない文字列。
    Not,
}

impl Glob {
    #[must_use]
    pub fn new(pattern: &str, matches_dots: bool) -> Self {
        let pattern = pattern.strip_prefix("./").unwrap_or(pattern);
        let pattern: Vec<char> = pattern.chars().collect();
        Self {
            pattern: parse(&pattern, 0),
            matches_dots,
        }
    }

    /// `/` で区切った相対パス `path` の全体に当たるか。
    #[must_use]
    pub fn matches(&self, path: &str) -> bool {
        let path: Vec<char> = path.chars().collect();
        let ends = self.advance(&self.pattern, &path, BTreeSet::from([0]));
        ends.contains(&path.len())
    }

    /// `starts` のどれかから `tokens` に当たった後の位置。
    fn advance(&self, tokens: &[Token], path: &[char], starts: BTreeSet<usize>) -> BTreeSet<usize> {
        let mut places = starts;
        for token in tokens {
            if places.is_empty() {
                break;
            }
            places = self.step(token, path, places);
        }
        places
    }

    fn step(&self, token: &Token, path: &[char], starts: BTreeSet<usize>) -> BTreeSet<usize> {
        // 名前の初めの `.` には、書かれたときだけ当たる。
        let is_hidden = |at: usize| {
            !self.matches_dots && path.get(at) == Some(&'.') && (at == 0 || path[at - 1] == '/')
        };
        let one = |accepts: &dyn Fn(char) -> bool| {
            let mut found = BTreeSet::new();
            for at in &starts {
                if path.get(*at).is_some_and(|letter| accepts(*letter)) {
                    found.insert(at + 1);
                }
            }
            found
        };
        match token {
            Token::Character(expected) => one(&|letter| letter == *expected),
            Token::Any | Token::Class { .. } => {
                let accepts = |letter: char| {
                    letter != '/'
                        && match token {
                            Token::Class { is_negated, ranges } => {
                                let mut ranges = ranges.iter();
                                let is_in =
                                    ranges.any(|(from, to)| (*from..=*to).contains(&letter));
                                is_in != *is_negated
                            }
                            _ => true,
                        }
                };
                let shown = starts.iter().filter(|at| !is_hidden(**at));
                shown
                    .filter(|at| path.get(**at).is_some_and(|letter| accepts(*letter)))
                    .map(|at| at + 1)
                    .collect()
            }
            Token::Star => {
                let mut found = BTreeSet::new();
                for start in starts {
                    // 空文字列としても当たらない。`*.sh` は `.sh` に当たらない。
                    if is_hidden(start) {
                        continue;
                    }
                    found.insert(start);
                    let mut at = start;
                    while path.get(at).is_some_and(|letter| *letter != '/') {
                        at += 1;
                        // 先は、前の始まりから見終えている。
                        if !found.insert(at) {
                            break;
                        }
                    }
                }
                found
            }
            Token::Directories => {
                let mut found = BTreeSet::new();
                for start in starts {
                    let mut at = start;
                    while found.insert(at) && !is_hidden(at) {
                        let rest = path.get(at..).unwrap_or_default();
                        let Some(slash) = rest.iter().position(|letter| *letter == '/') else {
                            break;
                        };
                        at += slash + 1;
                    }
                }
                found
            }
            Token::Rest => {
                let shown = |start: usize| (start..path.len()).all(|at| !is_hidden(at));
                let is_matched = starts.into_iter().any(shown);
                is_matched.then_some(path.len()).into_iter().collect()
            }
            Token::Group(Repeat::Not, inner) => {
                let mut found = BTreeSet::new();
                for start in starts.into_iter().filter(|start| !is_hidden(*start)) {
                    let excluded = self.any(inner, path, &BTreeSet::from([start]));
                    let rest = path.get(start..).unwrap_or_default();
                    let length = rest.iter().position(|letter| *letter == '/');
                    let end = start + length.unwrap_or(rest.len());
                    found.extend((start..=end).filter(|at| !excluded.contains(at)));
                }
                found
            }
            Token::Group(repeat, inner) => {
                let mut found = self.any(inner, path, &starts);
                if matches!(repeat, Repeat::Any | Repeat::Many) {
                    let mut last = found.clone();
                    while !last.is_empty() {
                        let next = self.any(inner, path, &last);
                        last = next.difference(&found).copied().collect();
                        found.extend(&last);
                    }
                }
                if matches!(repeat, Repeat::Optional | Repeat::Any) {
                    found.extend(starts);
                }
                found
            }
        }
    }

    fn any(
        &self,
        inner: &[Vec<Token>],
        path: &[char],
        starts: &BTreeSet<usize>,
    ) -> BTreeSet<usize> {
        let ends = inner.iter();
        ends.flat_map(|tokens| self.advance(tokens, path, starts.clone()))
            .collect()
    }
}

fn parse(pattern: &[char], depth: usize) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut at = 0;
    while let Some(letter) = pattern.get(at).copied() {
        let rest = &pattern[at..];
        let group = |repeat, open: usize| {
            let (inner, length) = group(&rest[open..], depth)?;
            Some((Token::Group(repeat, inner), open + length))
        };
        let read = match (letter, rest.get(1)) {
            ('@', Some('(')) => group(Repeat::Once, 1),
            ('?', Some('(')) => group(Repeat::Optional, 1),
            ('*', Some('(')) => group(Repeat::Any, 1),
            ('+', Some('(')) => group(Repeat::Many, 1),
            ('!', Some('(')) => group(Repeat::Not, 1),
            ('{', _) => group(Repeat::Once, 0),
            ('[', _) => class(rest),
            ('\\', Some(next)) => Some((Token::Character(*next), 2)),
            ('?', _) => Some((Token::Any, 1)),
            ('*', _) => {
                let stars = rest.iter().take_while(|letter| **letter == '*').count();
                // `(` の前の `*` は、`*(…)` の始まり。
                let stars = if stars > 1 && rest.get(stars) == Some(&'(') {
                    stars - 1
                } else {
                    stars
                };
                let starts_name = at == 0 || pattern[at - 1] == '/';
                Some(match rest.get(stars) {
                    None if stars > 1 && starts_name => (Token::Rest, stars),
                    Some('/') if stars > 1 && starts_name => (Token::Directories, stars + 1),
                    _ => (Token::Star, stars),
                })
            }
            _ => None,
        };
        let (token, length) = read.unwrap_or((Token::Character(letter), 1));
        tokens.push(token);
        at += length;
    }
    tokens
}

/// `(a|b)` か `{a,b}`。選択肢と、読んだ長さ。閉じていないか、`{a}` のように選べなければ `None`。
fn group(pattern: &[char], depth: usize) -> Option<(Vec<Vec<Token>>, usize)> {
    if depth >= MAX_DEPTH {
        return None;
    }
    let is_brace = pattern.first() == Some(&'{');
    let separator = if is_brace { ',' } else { '|' };
    let mut open = Vec::new();
    // 読むのは、選択肢が揃ってから。`{{{…}}}` を、深さごとに 2 度ずつ読むと、終わらない。
    let mut parts = Vec::new();
    let mut start = 1;
    let mut at = 0;
    while let Some(letter) = pattern.get(at) {
        match letter {
            '\\' => at += 1,
            '(' => open.push(')'),
            '{' => open.push('}'),
            ')' | '}' if open.last() == Some(letter) => {
                open.pop();
                if open.is_empty() {
                    parts.push(&pattern[start..at]);
                    if is_brace && parts.len() == 1 {
                        return None;
                    }
                    let parts = parts.into_iter().map(|part| parse(part, depth + 1));
                    return Some((parts.collect(), at + 1));
                }
            }
            _ if *letter == separator && open.len() == 1 => {
                parts.push(&pattern[start..at]);
                start = at + 1;
            }
            _ => {}
        }
        at += 1;
    }
    None
}

/// `[a-z]`・`[!a]`・`[^a]`。
fn class(pattern: &[char]) -> Option<(Token, usize)> {
    let is_negated = matches!(pattern.get(1), Some('!' | '^'));
    let first = if is_negated { 2 } else { 1 };
    let mut ranges = Vec::new();
    let mut at = first;
    loop {
        let letter = *pattern.get(at)?;
        if letter == ']' && at > first {
            let token = Token::Class { is_negated, ranges };
            return Some((token, at + 1));
        }
        match (pattern.get(at + 1), pattern.get(at + 2)) {
            (Some('-'), Some(last)) if *last != ']' => {
                ranges.push((letter, *last));
                at += 3;
            }
            _ => {
                ranges.push((letter, letter));
                at += 1;
            }
        }
    }
}
