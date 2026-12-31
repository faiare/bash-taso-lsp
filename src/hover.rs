// Ported from bash-language-server (MIT, Copyright (c) 2018 Mads Hartmann): server/src/server.ts, server/src/analyser.ts @ e80ae931e3c85188594d8c2600036d62d3dec245
//! ホバー。explainshell、宣言、コマンドの説明の順に探す。

use std::sync::atomic::{AtomicBool, Ordering};

use crate::declarations::SymbolKind;
use crate::describe::{describe, fenced};
use crate::documentation::documentation;
use crate::external::{Tools, explainshell};
use crate::html;
use crate::log::log;
use crate::origin::{Origin, symbol_at, word_at};
use crate::syntax::{Kind, Node};

/// 組み込みコマンドと予約語。同じ名前の宣言があっても、コマンドの説明を見せる。
const SHELL_WORDS: &[&str] = &[
    // `compgen -b`。
    ".", ":", "[", "alias", "bg", "bind", "break", "builtin", "caller", "cd", "command", "compgen",
    "compopt", "complete", "continue", "declare", "dirs", "disown", "echo", "enable", "eval",
    "exec", "exit", "export", "false", "fc", "fg", "getopts", "hash", "help", "history", "jobs",
    "kill", "let", "local", "logout", "popd", "printf", "pushd", "pwd", "read", "readonly",
    "return", "set", "shift", "shopt", "source", "suspend", "test", "times", "trap", "true",
    "type", "typeset", "ulimit", "umask", "unalias", "unset", "wait",
    // https://www.gnu.org/software/bash/manual/html_node/Reserved-Word-Index.html
    "!", "[[", "]]", "{", "}", "case", "do", "done", "elif", "else", "esac", "fi", "for",
    "function", "if", "in", "select", "then", "time", "until", "while",
];

/// ホバーに要るもの。
pub struct Request<'a> {
    pub origin: Origin<'a>,
    pub offset: u32,
    pub tools: &'a Tools,
    /// 設定 `explainshellEndpoint`。空なら通信しない。
    pub endpoint: &'a str,
    /// 相手が Markdown を受け取るか。
    pub markdown: bool,
}

/// カーソルの下のものの説明。伝えることがなければ `None`。
#[must_use]
pub fn hover(request: &Request, cancelled: &AtomicBool) -> Option<String> {
    let Request {
        ref origin,
        offset,
        tools,
        endpoint,
        markdown,
    } = *request;
    let word = word_at(origin.tree, offset)?;
    if word.starts_with('#') {
        return None;
    }
    let node = origin.tree.node_at(offset);
    let is_variable = is_in_expansion(node)
        || symbol_at(origin.tree, offset).is_some_and(|at| at.kind == SymbolKind::Variable);
    if !endpoint.is_empty()
        && !is_variable
        && let Some(found) = explained(endpoint, node, offset, markdown, cancelled)
    {
        return Some(found);
    }
    if cancelled.load(Ordering::Relaxed) {
        return None;
    }

    let declared = origin.declared(word, offset);
    if !is_variable
        && (SHELL_WORDS.contains(&word) || declared.is_empty() && tools.executables.contains(word))
    {
        let found = documentation(tools, word, cancelled)?;
        return Some(if markdown {
            fenced("man", &found)
        } else {
            found.to_string()
        });
    }
    let line = origin.tree.line(offset);
    let declared = origin.unique(declared).into_iter();
    // カーソルのある行の宣言は、見れば分かる。
    let mut declared =
        declared.filter(|found| *found.path != *origin.path || found.symbol.line != line);
    let only = declared.next()?;
    // 変数と関数が同じ名前なら、どちらとも決められない。
    declared
        .next()
        .is_none()
        .then(|| describe(origin, &only, markdown))
}

/// `$!` や `${!a}` の `!` のような、展開の一部か。同じ綴りの予約語ではない。
fn is_in_expansion(node: Node) -> bool {
    node.kind() == Kind::SpecialVariableName
        || !node.is_named() && node.parent().is_some_and(Node::is_expansion)
}

/// explainshell の説明。失敗したら、ほかの説明に移る。
fn explained(
    endpoint: &str,
    node: Node,
    offset: u32,
    markdown: bool,
    cancelled: &AtomicBool,
) -> Option<String> {
    // 引数の説明には、コマンドの全体が要る。広げすぎると改行が入り、explainshell が受け付けない。
    let asked = match node.kind() {
        Kind::Word => node.parent()?,
        _ => node,
    };
    let command = asked.text();
    // explainshell は Python なので、位置を文字の数で数える。
    let before = command.get(..offset.checked_sub(asked.start())? as usize)?;
    match explainshell::explain(endpoint, command, before.chars().count(), cancelled) {
        Ok(html) => {
            let found = html::render(&html?, markdown);
            (!found.is_empty()).then_some(found)
        }
        Err(cause) => {
            if !cancelled.load(Ordering::Relaxed) {
                log!(Warning, "cannot ask explainshell: {cause}");
            }
            None
        }
    }
}
