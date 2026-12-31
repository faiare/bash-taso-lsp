// Ported from bash-language-server (MIT, Copyright (c) 2018 Mads Hartmann): server/src/util/input-declarations.ts @ e80ae931e3c85188594d8c2600036d62d3dec245
//! `read`・`readarray`・`mapfile` の入力先の変数。
//!
//! 名前のそのまま書かれたものだけ。省いたときの `REPLY` などと、実行しないと決まらない名前は扱わない。

use std::collections::HashMap;

use super::{Field, Kind, Node, Tree};
use crate::text::TextRange;

/// 入力先の変数。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Input {
    /// 引用符を除いた名前。
    pub range: TextRange,
    /// 値の入る位置（コマンドの終わり）。
    pub available_from: u32,
}

/// 木のすべての入力先。節の番号で引く。
pub(super) fn collect(tree: &Tree) -> HashMap<u32, Input> {
    let commands = tree.root().descendants();
    let commands = commands.filter(|node| node.kind() == Kind::Command);
    commands.flat_map(inputs).collect()
}

fn inputs(command: Node) -> Vec<(u32, Input)> {
    let name = command.child_by_field(Field::Name).map(Node::text);
    let is_read = match name {
        Some("read") => true,
        Some("readarray" | "mapfile") => false,
        _ => return Vec::new(),
    };
    // パイプラインなどの別のプロセスでは、変数が残らない。
    let is_apart = |node: Node| {
        let next = node.next_sibling();
        next.is_some_and(|next| next.kind() == Kind::Ampersand)
    };
    let mut around = command.ancestors();
    if is_apart(command)
        || around.any(|parent| {
            parent.is(&[
                Kind::Pipeline,
                Kind::CommandSubstitution,
                Kind::ProcessSubstitution,
            ]) || is_apart(parent)
        })
    {
        return Vec::new();
    }

    let (flags, with_values) = if is_read {
        ("ersE", "adinNptu")
    } else {
        ("t", "dnOscuC")
    };
    let destination = |node: Node, offset: usize| destination(command, node, offset);
    let mut found = Vec::new();
    // `read -a` の配列。名前が分からなければ `Some(None)`。
    let mut array = None;
    let mut in_options = true;
    let mut arguments = command.children_by_field(Field::Argument);
    while let Some(argument) = arguments.next() {
        if in_options {
            // 展開すると、オプションの並びが変わるかもしれない。
            let Some(value) = argument.static_string() else {
                return Vec::new();
            };
            if value == "--" {
                in_options = false;
                continue;
            }
            if value.starts_with('-') && value.len() > 1 {
                for (at, option) in value.char_indices().skip(1) {
                    if flags.contains(option) {
                        continue;
                    }
                    if !with_values.contains(option) {
                        return Vec::new();
                    }
                    let is_attached = at + 1 < value.len();
                    let operand = if is_attached {
                        Some(argument)
                    } else {
                        arguments.next()
                    };
                    let operand = operand.filter(|operand| {
                        operand.kind() == Kind::Number || operand.static_string().is_some()
                    });
                    let Some(operand) = operand else {
                        return Vec::new();
                    };
                    if option == 'a' && is_read {
                        array = Some(destination(operand, if is_attached { at + 1 } else { 0 }));
                    }
                    break;
                }
                continue;
            }
            in_options = false;
        }
        // `read -a` は、ほかの入力先を使わない。
        if array.is_some() {
            continue;
        }
        let Some(input) = destination(argument, 0) else {
            break;
        };
        found.push(input);
        if !is_read {
            break;
        }
    }
    match array {
        Some(array) => array.into_iter().collect(),
        None => found,
    }
}

/// `node` の値の `offset` より後の名前。全体を引用符で囲んだものはよいが、つないだものは除く。
fn destination(command: Node, node: Node, offset: usize) -> Option<(u32, Input)> {
    let quote = match node.kind() {
        Kind::Word => 0,
        Kind::String | Kind::RawString => 1,
        _ => return None,
    };
    let value = node.static_string()?;
    let name = value.get(offset..)?;
    let text = node.text();
    let is_literal = text.get(quote..text.len() - quote) == Some(&*value);
    if !is_literal || !is_variable_name(name) {
        return None;
    }
    let start = node.start() as usize + quote + offset;
    let input = Input {
        range: TextRange::at(start, name.len()),
        available_from: command.end(),
    };
    Some((node.id(), input))
}

/// 変数の名前に使える文字だけか。
#[must_use]
pub fn is_variable_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == b'_')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}
