// Ported from bash-language-server (MIT, Copyright (c) 2018 Mads Hartmann): server/src/util/variable-declarations.ts @ e80ae931e3c85188594d8c2600036d62d3dec245
//! 関数の中だけの変数の宣言（`local`・`declare`・`typeset`）。

use std::collections::HashMap;

use crate::syntax::{Field, Kind, Node};

/// 関数の中の `command` が宣言する、その関数だけの変数の名前の節。
///
/// `-g` などで、関数の外の変数になるか、宣言でなくなるものは空。
#[must_use]
pub fn locals(command: Node) -> Vec<Node> {
    if command.kind() != Kind::DeclarationCommand || !is_local_keyword(command) {
        return Vec::new();
    }
    if command.ancestor(&[Kind::FunctionDefinition]).is_none() {
        return Vec::new();
    }
    let mut found = Vec::new();
    let mut in_options = true;
    for argument in command.named_children() {
        let name = if argument.kind() == Kind::VariableName {
            Some(argument)
        } else {
            argument.child_by_field(Field::Name)
        };
        let name = match name {
            Some(name) if name.kind() == Kind::Subscript => name.child_by_field(Field::Name),
            name => name,
        };
        if in_options {
            if let Some(option) = argument.static_string() {
                if option == "--" {
                    in_options = false;
                    continue;
                }
                if option.starts_with(['-', '+']) && option.len() > 1 {
                    let letters = &option[1..];
                    let is_known = letters.chars().all(|letter| "aAgiIlnrtux".contains(letter));
                    if !is_known || (option.starts_with('-') && letters.contains('g')) {
                        return Vec::new();
                    }
                    continue;
                }
            }
            // 展開すると、`-g` などになるかもしれない。
            if name.is_none() {
                return Vec::new();
            }
            in_options = false;
        }
        found.extend(name.filter(|name| name.kind() == Kind::VariableName));
    }
    found
}

/// 関数の中では、その関数だけの変数を作る命令か。
#[must_use]
pub fn is_local_keyword(command: Node) -> bool {
    let keyword = command.first_child().map(Node::text);
    matches!(keyword, Some("local" | "declare" | "typeset"))
}

/// 関数の本体 `body` のすぐ下で、必ず宣言される変数の名前と、宣言の終わり。
#[must_use]
pub fn unconditional_locals(body: Node<'_>) -> HashMap<&str, u32> {
    let mut found = HashMap::new();
    for statement in body.named_children() {
        let next = statement.next_sibling();
        if next.is_some_and(|next| next.kind() == Kind::Ampersand) {
            continue;
        }
        for name in locals(statement) {
            found.entry(name.text()).or_insert(statement.end());
        }
    }
    found
}
