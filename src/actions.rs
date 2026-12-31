// Ported from bash-language-server (MIT, Copyright (c) 2018 Mads Hartmann): server/src/shellcheck/index.ts, server/src/shellcheck/code-actions.ts, server/src/shellcheck/directive.ts @ e80ae931e3c85188594d8c2600036d62d3dec245
// The conversion of ShellCheck's fixes is adapted there from vscode-shellcheck (MIT, Copyright (c) Timon Wong).
//! ShellCheck の見つけたことの、直し方と、知らせないようにするコメント。

use std::cmp::Reverse;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::external::shellcheck::{Finding, Replacement};
use crate::syntax::{Kind, Node, Tree};
use crate::text::TextRange;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Action {
    pub title: String,
    /// 重ならず、書かれた順。同じ位置に入れるものは、並べる順。
    pub edits: Vec<Edit>,
    /// 誤りを直すか。偽なら、知らせないようにするだけ。
    pub is_fix: bool,
    /// 規則の番号。
    pub code: u32,
    /// 直すものの範囲。
    pub fixes: Vec<TextRange>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Edit {
    pub range: TextRange,
    pub text: String,
}

/// 上のコメントで、規則を無効にできるもの。
const COMMANDS: [Kind; 17] = [
    Kind::Command,
    Kind::DeclarationCommand,
    Kind::UnsetCommand,
    Kind::VariableAssignment,
    Kind::TestCommand,
    Kind::NegatedCommand,
    Kind::Pipeline,
    Kind::List,
    Kind::RedirectedStatement,
    Kind::CompoundStatement,
    Kind::Subshell,
    Kind::IfStatement,
    Kind::WhileStatement,
    Kind::ForStatement,
    Kind::CStyleForStatement,
    Kind::CaseStatement,
    Kind::FunctionDefinition,
];

/// 完結した命令が並ぶもの。ほかの中では、式やパイプの途中なので、コメントを置けない。
const CONTAINERS: [Kind; 11] = [
    Kind::Program,
    Kind::CompoundStatement,
    Kind::Subshell,
    Kind::IfStatement,
    Kind::ElifClause,
    Kind::ElseClause,
    Kind::WhileStatement,
    Kind::DoGroup,
    Kind::CaseItem,
    Kind::CommandSubstitution,
    Kind::ProcessSubstitution,
];

/// `findings` のうち、`range` に触れるものへの提案。
#[must_use]
pub fn find(
    tree: &Tree,
    findings: &[Finding],
    range: TextRange,
    cancelled: &AtomicBool,
) -> Vec<Action> {
    let asked = findings
        .iter()
        .filter(|finding| finding.range.start <= range.end && range.start <= finding.range.end);
    let asked: Vec<&Finding> = asked.collect();
    if asked.is_empty() {
        return Vec::new();
    }
    let commands = commands_at(tree, asked.iter().map(|finding| finding.range.start));
    let mut top = tree.root().named_children();
    let mut header = Vec::new();
    let first = loop {
        match top.next() {
            Some(comment) if comment.kind() == Kind::Comment => header.push(comment),
            first => break first,
        }
    };
    let file_line = u32::from(tree.source.starts_with("#!"));

    let mut found = Actions::default();
    for (finding, command) in asked.into_iter().zip(commands) {
        if cancelled.load(Ordering::Relaxed) {
            break;
        }
        let code = finding.code;
        if let Some(edits) = edits(&finding.fix) {
            let title = || format!("Apply fix for SC{code}");
            let key = Key::Fix(code, edits.clone());
            found.add(key, finding, title, || Some(edits));
        }
        // 初めの命令の上に書くと、ファイル全体に効く。
        if let Some(command) = command.filter(|command| Some(*command) != first) {
            let title = || format!("Disable ShellCheck rule SC{code} for this command");
            found.add(Key::Command(code, command.id()), finding, title, || {
                let line = command.line();
                let text = line_text(tree, line);
                let indentation = &text[..text.len() - text.trim_start_matches([' ', '\t']).len()];
                let edit = disabling(tree, code, &comments_above(command), line, indentation)?;
                Some(vec![edit])
            });
        }
        let title = || format!("Disable ShellCheck rule SC{code} for the entire file");
        found.add(Key::File(code), finding, title, || {
            Some(vec![disabling(tree, code, &header, file_line, "")?])
        });
    }
    found.list
}

/// 同じことをする提案は、1 つにする。
#[derive(PartialEq, Eq, Hash)]
enum Key {
    Fix(u32, Vec<Edit>),
    /// 命令の節の番号。
    Command(u32, u32),
    File(u32),
}

#[derive(Default)]
struct Actions {
    list: Vec<Action>,
    /// `list` の中の場所。編集がなければ `None`。
    known: HashMap<Key, Option<usize>>,
}

impl Actions {
    fn add(
        &mut self,
        key: Key,
        finding: &Finding,
        title: impl FnOnce() -> String,
        edits: impl FnOnce() -> Option<Vec<Edit>>,
    ) {
        let is_fix = matches!(key, Key::Fix(..));
        let list = &mut self.list;
        let place = *self.known.entry(key).or_insert_with(|| {
            list.push(Action {
                title: title(),
                edits: edits()?,
                is_fix,
                code: finding.code,
                fixes: Vec::new(),
            });
            Some(list.len() - 1)
        });
        if let Some(place) = place {
            list[place].fixes.push(finding.range);
        }
    }
}

/// ShellCheck の直し方を、まとめて当てられる編集にしたもの。重なっていれば `None`。
fn edits(fix: &[Replacement]) -> Option<Vec<Edit>> {
    let mut fix: Vec<&Replacement> = fix.iter().collect();
    fix.sort_by_key(|replacement| Reverse(replacement.precedence));
    // 同じ位置に入れるものを、ShellCheck が 1 つずつ当てたときと同じ順に並べる。
    let mut groups: HashMap<TextRange, (Vec<&Replacement>, usize)> = HashMap::new();
    for replacement in fix {
        let (group, next) = groups.entry(replacement.range).or_default();
        group.insert(*next, replacement);
        *next += usize::from(replacement.is_before);
    }
    let mut groups: Vec<_> = groups.into_iter().collect();
    groups.sort_unstable_by_key(|(range, _)| *range);
    let ordered = groups.into_iter().flat_map(|(_, (group, _))| group);
    let edits: Vec<Edit> = ordered
        .map(|replacement| Edit {
            range: replacement.range,
            text: replacement.text.clone(),
        })
        .collect();
    let mut pairs = edits.windows(2);
    let is_apart = pairs.all(|pair| pair[0].range.end <= pair[1].range.start);
    (is_apart && !edits.is_empty()).then_some(edits)
}

/// それぞれの位置を含む、いちばん内側の、すぐ上にコメントを書ける命令。
///
/// 位置が多くても、木を 1 度だけたどる。
fn commands_at(tree: &Tree, offsets: impl Iterator<Item = u32>) -> Vec<Option<Node<'_>>> {
    let mut offsets: Vec<(usize, u32)> = offsets.enumerate().collect();
    offsets.sort_by_key(|(_, offset)| *offset);
    let mut found = vec![None; offsets.len()];
    let mut commands = tree
        .root()
        .descendants()
        .filter(|node| can_be_annotated(*node))
        .peekable();
    // 位置を含みうる命令。外側が先。
    let mut around: Vec<Node> = Vec::new();
    for (number, offset) in offsets {
        while let Some(command) = commands.next_if(|command| command.start() <= offset) {
            while around
                .pop_if(|last| last.end() <= command.start())
                .is_some()
            {}
            around.push(command);
        }
        while around.pop_if(|last| last.end() <= offset).is_some() {}
        found[number] = around.last().copied();
    }
    found
}

fn can_be_annotated(node: Node) -> bool {
    node.is(&COMMANDS)
        && !node.has_error()
        && node.parent().is_some_and(|parent| parent.is(&CONTAINERS))
        && is_first_in_line(node)
}

/// 字下げとみなす長さの上限。長い空白の後ろに命令が並ぶと、命令ごとに数え直してしまう。
const MAX_INDENTATION: usize = 1000;

/// 行の中で、前に空白しかないか。長すぎる空白は、字下げとみなさない。
fn is_first_in_line(node: Node) -> bool {
    let tree = node.tree();
    let before = TextRange::new(tree.line_start(node.line()), node.start());
    let before = before.of(&tree.source);
    before.len() <= MAX_INDENTATION && before.bytes().all(|byte| matches!(byte, b' ' | b'\t'))
}

/// すぐ上に続くコメント。上のものが先。
fn comments_above(command: Node<'_>) -> Vec<Node<'_>> {
    let above = std::iter::successors(command.previous_named_sibling(), |node| {
        node.previous_named_sibling()
    });
    let above = above.take_while(|node| node.kind() == Kind::Comment);
    let mut comments: Vec<Node> = above.collect();
    comments.reverse();
    comments
}

/// 行の中身。改行は含まない。
fn line_text(tree: &Tree, line: u32) -> &str {
    let range = TextRange::new(tree.line_start(line), tree.line_start(line + 1));
    let text = range.of(&tree.source);
    match text.strip_suffix('\n') {
        Some(text) => text.strip_suffix('\r').unwrap_or(text),
        None => text,
    }
}

/// 規則 `code` を無効にする編集。`comments` に `disable` があれば足し、なければ行 `line` の前に書く。
///
/// もう無効になっていれば `None`。
fn disabling(
    tree: &Tree,
    code: u32,
    comments: &[Node],
    line: u32,
    indentation: &str,
) -> Option<Edit> {
    for comment in comments
        .iter()
        .filter(|comment| is_first_in_line(**comment))
    {
        let start = tree.line_start(comment.line());
        match add_disabled_rule(line_text(tree, comment.line()), code) {
            Added::Unlisted => {}
            Added::Covered => return None,
            Added::Extended(rules, text) => {
                let range = TextRange::new(start + rules.start, start + rules.end);
                return Some(Edit { range, text });
            }
        }
    }
    let newline = match tree.source.split_once('\n') {
        Some((first, _)) if first.ends_with('\r') => "\r\n",
        _ => "\n",
    };
    // シバンの行だけで、改行のないファイル。
    let before = if line < tree.line_count() {
        ""
    } else {
        newline
    };
    let at = tree.line_start(line);
    Some(Edit {
        range: TextRange::new(at, at),
        text: format!("{before}{indentation}# shellcheck disable=SC{code}{newline}"),
    })
}

/// 規則を足した結果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Added {
    /// 書き足せる `disable` がない。
    Unlisted,
    /// もう含まれている。
    Covered,
    /// 行の中の、規則の並びの範囲と、新しい並び。ほかのディレクティブとコメントは変えない。
    Extended(TextRange, String),
}

/// コメントの行 `line` の `disable` に、規則 `code` を足す。
#[must_use]
pub fn add_disabled_rule(line: &str, code: u32) -> Added {
    let blank = [' ', '\t'];
    let directives = line.trim_start_matches(blank).strip_prefix('#');
    let directives = directives.and_then(|text| {
        let text = text.trim_start_matches(blank).strip_prefix("shellcheck")?;
        text.starts_with(blank)
            .then(|| text.trim_start_matches(blank))
    });
    let Some(directives) = directives.filter(|_| !line.ends_with('\\')) else {
        return Added::Unlisted;
    };
    let name = format!("SC{code}");
    for word in words(directives) {
        let Some(rules) = word.strip_prefix("disable=") else {
            continue;
        };
        let mut rules_written: Vec<&str> = rules.split(',').collect();
        let read: Option<Vec<Rule>> = rules_written.iter().map(|rule| Rule::read(rule)).collect();
        let Some(read) = read else {
            continue;
        };
        if read.iter().any(|rule| rule.covers(code)) {
            return Added::Covered;
        }
        rules_written.push(&name);
        rules_written.sort_by_key(|rule| Rule::read(rule).map_or(code, |rule| rule.first()));
        // どの部分も `line` の一部なので、番地の差が位置になる。
        let start = rules.as_ptr() as usize - line.as_ptr() as usize;
        let range = TextRange::at(start, rules.len());
        return Added::Extended(range, rules_written.join(","));
    }
    Added::Unlisted
}

/// 後ろのコメントまでの、空白で区切った語。引用符の中の空白と `#` は、語の一部。
fn words(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = text;
    std::iter::from_fn(move || {
        loop {
            rest = rest.trim_start();
            let first = rest.chars().next().filter(|first| *first != '#')?;
            let mut length = 0;
            while let Some(letter) = rest[length..].chars().next() {
                length += match letter {
                    '#' => break,
                    '"' | '\'' => match rest[length + 1..].find(letter) {
                        Some(inner) => inner + 2,
                        None => break,
                    },
                    _ if letter.is_whitespace() => break,
                    _ => letter.len_utf8(),
                };
            }
            // 閉じていない引用符は、読み飛ばす。
            let (word, after) = rest.split_at(length.max(first.len_utf8()));
            rest = after;
            if length > 0 {
                return Some(word);
            }
        }
    })
}

/// `disable` に並ぶもの。
enum Rule {
    All,
    One(u32),
    Range(u32, u32),
}

impl Rule {
    /// `SC2086`・`2086`・`SC2000-SC2100`・`all`。番号は 4 桁。
    fn read(written: &str) -> Option<Self> {
        let number = |written: &str| {
            let digits = written.strip_prefix("SC").unwrap_or(written);
            let is_number = digits.len() == 4 && digits.bytes().all(|byte| byte.is_ascii_digit());
            is_number.then(|| digits.parse().ok()).flatten()
        };
        Some(match written.split_once('-') {
            _ if written == "all" => Self::All,
            Some((first, last)) => Self::Range(number(first)?, number(last)?),
            None => Self::One(number(written)?),
        })
    }

    fn covers(&self, code: u32) -> bool {
        match *self {
            Self::All => true,
            Self::One(rule) => rule == code,
            Self::Range(first, last) => (first..=last).contains(&code),
        }
    }

    fn first(&self) -> u32 {
        match *self {
            Self::All => 0,
            Self::One(first) | Self::Range(first, _) => first,
        }
    }
}
