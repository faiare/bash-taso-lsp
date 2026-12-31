//! 節の種類とフィールド。名前は tree-sitter-bash の文法のもの。

use std::sync::LazyLock;

macro_rules! named {
    ($(#[$note:meta])* $list:ident { $($(#[$about:meta])* $variant:ident = $name:literal,)* } $(#[$rest:meta])* $other:ident) => {
        $(#[$note])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum $list {
            $($(#[$about])* $variant,)*
            $(#[$rest])*
            $other,
        }

        impl $list {
            fn of(name: &str) -> Self {
                match name {
                    $($name => Self::$variant,)*
                    _ => Self::$other,
                }
            }
        }
    };
}

named! {
    /// 節の種類。文法の、名前の付いたものすべてと、規則の見る記号。
    Kind {
        AnsiCString = "ansi_c_string",
        ArithmeticExpansion = "arithmetic_expansion",
        Array = "array",
        BinaryExpression = "binary_expression",
        BraceExpression = "brace_expression",
        CStyleForStatement = "c_style_for_statement",
        CaseItem = "case_item",
        CaseStatement = "case_statement",
        Command = "command",
        CommandName = "command_name",
        CommandSubstitution = "command_substitution",
        Comment = "comment",
        CompoundStatement = "compound_statement",
        Concatenation = "concatenation",
        DeclarationCommand = "declaration_command",
        DoGroup = "do_group",
        ElifClause = "elif_clause",
        ElseClause = "else_clause",
        Error = "ERROR",
        Expansion = "expansion",
        ExtglobPattern = "extglob_pattern",
        FileDescriptor = "file_descriptor",
        FileRedirect = "file_redirect",
        ForStatement = "for_statement",
        FunctionDefinition = "function_definition",
        HeredocBody = "heredoc_body",
        HeredocContent = "heredoc_content",
        HeredocEnd = "heredoc_end",
        HeredocRedirect = "heredoc_redirect",
        HeredocStart = "heredoc_start",
        HerestringRedirect = "herestring_redirect",
        IfStatement = "if_statement",
        List = "list",
        NegatedCommand = "negated_command",
        Number = "number",
        ParenthesizedExpression = "parenthesized_expression",
        Pipeline = "pipeline",
        PostfixExpression = "postfix_expression",
        ProcessSubstitution = "process_substitution",
        Program = "program",
        RawString = "raw_string",
        RedirectedStatement = "redirected_statement",
        Regex = "regex",
        SimpleExpansion = "simple_expansion",
        SpecialVariableName = "special_variable_name",
        String = "string",
        StringContent = "string_content",
        Subscript = "subscript",
        Subshell = "subshell",
        TernaryExpression = "ternary_expression",
        TestCommand = "test_command",
        TestOperator = "test_operator",
        TranslatedString = "translated_string",
        UnaryExpression = "unary_expression",
        UnsetCommand = "unset_command",
        VariableAssignment = "variable_assignment",
        VariableAssignments = "variable_assignments",
        VariableName = "variable_name",
        WhileStatement = "while_statement",
        Word = "word",
        /// `&`。
        Ampersand = "&",
    }
    /// ほかのもの。
    Token
}

named! {
    /// 親の中での役割。
    Field {
        Argument = "argument",
        Body = "body",
        Condition = "condition",
        Descriptor = "descriptor",
        Destination = "destination",
        Index = "index",
        Name = "name",
        Operator = "operator",
        Redirect = "redirect",
        Value = "value",
        Variable = "variable",
    }
    /// 役割がないか、使わないもの。
    Other
}

/// 文法の番号から [`Kind`] と [`Field`] を引く表。
pub(super) struct Names {
    kinds: Vec<Kind>,
    fields: Vec<Field>,
}

impl Names {
    pub fn kind(&self, id: u16) -> Kind {
        // `ERROR` の番号は、表の外にある。
        let kind = self.kinds.get(usize::from(id));
        kind.copied().unwrap_or(Kind::Error)
    }

    pub fn field(&self, id: Option<u16>) -> Field {
        let field = id.and_then(|id| self.fields.get(usize::from(id)));
        field.copied().unwrap_or(Field::Other)
    }
}

pub(super) static NAMES: LazyLock<Names> = LazyLock::new(|| {
    let language = tree_sitter::Language::from(tree_sitter_bash::LANGUAGE);
    let kinds = 0..u16::try_from(language.node_kind_count()).unwrap_or(u16::MAX);
    let fields = 0..=u16::try_from(language.field_count()).unwrap_or(u16::MAX - 1);
    Names {
        kinds: kinds
            .map(|id| Kind::of(language.node_kind_for_id(id).unwrap_or_default()))
            .collect(),
        fields: fields
            .map(|id| Field::of(language.field_name_for_id(id).unwrap_or_default()))
            .collect(),
    }
});

#[cfg(test)]
mod tests {
    use super::*;

    /// 文法を上げて種類の名前が変わったら、規則が黙って効かなくなる前に気づく。
    #[test]
    fn every_kind_is_in_the_grammar() {
        let language = tree_sitter::Language::from(tree_sitter_bash::LANGUAGE);
        let count = u16::try_from(language.node_kind_count()).unwrap();
        for id in 0..count {
            let name = language.node_kind_for_id(id).unwrap();
            let is_visible = language.node_kind_is_named(id) && language.node_kind_is_visible(id);
            if is_visible && Kind::of(name) == Kind::Token {
                panic!("{name} が Kind にない");
            }
        }
        let known = |kind| (0..count).any(|id| NAMES.kind(id) == kind);
        for kind in [Kind::Command, Kind::Word, Kind::Ampersand, Kind::Subshell] {
            assert!(known(kind), "{kind:?}");
        }
        assert_eq!(NAMES.kind(u16::MAX), Kind::Error);
        for field in [Field::Argument, Field::Name, Field::Variable] {
            assert!(NAMES.fields.contains(&field), "{field:?}");
        }
    }
}
