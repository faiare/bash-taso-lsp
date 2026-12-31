// Ported from bash-language-server (MIT, Copyright (c) 2018 Mads Hartmann): server/src/snippets.ts @ e80ae931e3c85188594d8c2600036d62d3dec245
//! 書き方のひな形。

/// 選ぶと、本文を書き込む候補。
#[derive(Debug, PartialEq, Eq)]
pub struct Snippet {
    pub label: &'static str,
    /// 1 行の説明。
    pub about: &'static str,
    /// LSP のスニペットの書き方の本文。
    pub body: &'static str,
}

pub const SNIPPETS: &[Snippet] = &[
    Snippet {
        label: "shebang",
        about: "shebang",
        body: "#!/usr/bin/env ${1|bash,sh|}",
    },
    Snippet {
        label: "shebang-with-arguments",
        about: "shebang-with-arguments",
        body: "#!/usr/bin/env ${1|-S,--split-string|} ${2|bash,sh|} ${3|argument ...|}",
    },
    Snippet {
        label: "and",
        about: "and operator",
        body: "${1:first-expression} && ${2:second-expression}",
    },
    Snippet {
        label: "or",
        about: "or operator",
        body: "${1:first-expression} || ${2:second-expression}",
    },
    Snippet {
        label: "if",
        about: "if operator",
        body: "if ${1:condition}; then\n\
            \t${2:command ...}\n\
            fi",
    },
    Snippet {
        label: "if-else",
        about: "if-else operator",
        body: "if ${1:condition}; then\n\
            \t${2:command ...}\n\
            else\n\
            \t${3:command ...}\n\
            fi",
    },
    Snippet {
        label: "if-less",
        about: "if with number comparison",
        body: "if (( \"${1:first-expression}\" < \"${2:second-expression}\" )); then\n\
            \t${3:command ...}\n\
            fi",
    },
    Snippet {
        label: "if-greater",
        about: "if with number comparison",
        body: "if (( \"${1:first-expression}\" > \"${2:second-expression}\" )); then\n\
            \t${3:command ...}\n\
            fi",
    },
    Snippet {
        label: "if-less-or-equal",
        about: "if with number comparison",
        body: "if (( \"${1:first-expression}\" <= \"${2:second-expression}\" )); then\n\
            \t${3:command ...}\n\
            fi",
    },
    Snippet {
        label: "if-greater-or-equal",
        about: "if with number comparison",
        body: "if (( \"${1:first-expression}\" >= \"${2:second-expression}\" )); then\n\
            \t${3:command ...}\n\
            fi",
    },
    Snippet {
        label: "if-equal",
        about: "if with number comparison",
        body: "if (( \"${1:first-expression}\" == \"${2:second-expression}\" )); then\n\
            \t${3:command ...}\n\
            fi",
    },
    Snippet {
        label: "if-not-equal",
        about: "if with number comparison",
        body: "if (( \"${1:first-expression}\" != \"${2:second-expression}\" )); then\n\
            \t${3:command ...}\n\
            fi",
    },
    Snippet {
        label: "if-string-equal",
        about: "if with string comparison",
        body: "if [[ \"${1:first-expression}\" == \"${2:second-expression}\" ]]; then\n\
            \t${3:command ...}\n\
            fi",
    },
    Snippet {
        label: "if-string-not-equal",
        about: "if with string comparison",
        body: "if [[ \"${1:first-expression}\" != \"${2:second-expression}\" ]]; then\n\
            \t${3:command ...}\n\
            fi",
    },
    Snippet {
        label: "if-string-empty",
        about: "if with string comparison (has [z]ero length)",
        body: "if [[ -z \"${1:expression}\" ]]; then\n\
            \t${2:command ...}\n\
            fi",
    },
    Snippet {
        label: "if-string-not-empty",
        about: "if with string comparison ([n]ot empty)",
        body: "if [[ -n \"${1:expression}\" ]]; then\n\
            \t${2:command ...}\n\
            fi",
    },
    Snippet {
        label: "if-defined",
        about: "if with variable existence check",
        body: "if [[ -n \"\\${${1:variable}+x}\" ]]; then\n\
            \t${2:command ...}\n\
            fi",
    },
    Snippet {
        label: "if-not-defined",
        about: "if with variable existence check",
        body: "if [[ -z \"\\${${1:variable}+x}\" ]]; then\n\
            \t${2:command ...}\n\
            fi",
    },
    Snippet {
        label: "while",
        about: "while operator",
        body: "while ${1:condition}; do\n\
            \t${2:command ...}\n\
            done",
    },
    Snippet {
        label: "while-less",
        about: "while with number comparison",
        body: "while (( \"${1:first-expression}\" < \"${2:second-expression}\" )); do\n\
            \t${3:command ...}\n\
            done",
    },
    Snippet {
        label: "while-greater",
        about: "while with number comparison",
        body: "while (( \"${1:first-expression}\" > \"${2:second-expression}\" )); do\n\
            \t${3:command ...}\n\
            done",
    },
    Snippet {
        label: "while-less-or-equal",
        about: "while with number comparison",
        body: "while (( \"${1:first-expression}\" <= \"${2:second-expression}\" )); do\n\
            \t${3:command ...}\n\
            done",
    },
    Snippet {
        label: "while-greater-or-equal",
        about: "while with number comparison",
        body: "while (( \"${1:first-expression}\" >= \"${2:second-expression}\" )); do\n\
            \t${3:command ...}\n\
            done",
    },
    Snippet {
        label: "while-equal",
        about: "while with number comparison",
        body: "while (( \"${1:first-expression}\" == \"${2:second-expression}\" )); do\n\
            \t${3:command ...}\n\
            done",
    },
    Snippet {
        label: "while-not-equal",
        about: "while with number comparison",
        body: "while (( \"${1:first-expression}\" != \"${2:second-expression}\" )); do\n\
            \t${3:command ...}\n\
            done",
    },
    Snippet {
        label: "while-string-equal",
        about: "while with string comparison",
        body: "while [[ \"${1:first-expression}\" == \"${2:second-expression}\" ]]; do\n\
            \t${3:command ...}\n\
            done",
    },
    Snippet {
        label: "while-string-not-equal",
        about: "while with string comparison",
        body: "while [[ \"${1:first-expression}\" != \"${2:second-expression}\" ]]; do\n\
            \t${3:command ...}\n\
            done",
    },
    Snippet {
        label: "while-string-empty",
        about: "while with string comparison (has [z]ero length)",
        body: "while [[ -z \"${1:expression}\" ]]; do\n\
            \t${2:command ...}\n\
            done",
    },
    Snippet {
        label: "while-string-not-empty",
        about: "while with string comparison ([n]ot empty)",
        body: "while [[ -n \"${1:expression}\" ]]; do\n\
            \t${2:command ...}\n\
            done",
    },
    Snippet {
        label: "while-defined",
        about: "while with variable existence check",
        body: "while [[ -n \"\\${${1:variable}+x}\" ]]; do\n\
            \t${2:command ...}\n\
            done",
    },
    Snippet {
        label: "while-not-defined",
        about: "while with variable existence check",
        body: "while [[ -z \"\\${${1:variable}+x}\" ]]; do\n\
            \t${2:command ...}\n\
            done",
    },
    Snippet {
        label: "until",
        about: "until operator",
        body: "until ${1:condition}; do\n\
            \t${2:command ...}\n\
            done",
    },
    Snippet {
        label: "until-less",
        about: "until with number comparison",
        body: "until (( \"${1:first-expression}\" < \"${2:second-expression}\" )); do\n\
            \t${3:command ...}\n\
            done",
    },
    Snippet {
        label: "until-greater",
        about: "until with number comparison",
        body: "until (( \"${1:first-expression}\" > \"${2:second-expression}\" )); do\n\
            \t${3:command ...}\n\
            done",
    },
    Snippet {
        label: "until-less-or-equal",
        about: "until with number comparison",
        body: "until (( \"${1:first-expression}\" <= \"${2:second-expression}\" )); do\n\
            \t${3:command ...}\n\
            done",
    },
    Snippet {
        label: "until-greater-or-equal",
        about: "until with number comparison",
        body: "until (( \"${1:first-expression}\" >= \"${2:second-expression}\" )); do\n\
            \t${3:command ...}\n\
            done",
    },
    Snippet {
        label: "until-equal",
        about: "until with number comparison",
        body: "until (( \"${1:first-expression}\" == \"${2:second-expression}\" )); do\n\
            \t${3:command ...}\n\
            done",
    },
    Snippet {
        label: "until-not-equal",
        about: "until with number comparison",
        body: "until (( \"${1:first-expression}\" != \"${2:second-expression}\" )); do\n\
            \t${3:command ...}\n\
            done",
    },
    Snippet {
        label: "until-string-equal",
        about: "until with string comparison",
        body: "until [[ \"${1:first-expression}\" == \"${2:second-expression}\" ]]; do\n\
            \t${3:command ...}\n\
            done",
    },
    Snippet {
        label: "until-string-not-equal",
        about: "until with string comparison",
        body: "until [[ \"${1:first-expression}\" != \"${2:second-expression}\" ]]; do\n\
            \t${3:command ...}\n\
            done",
    },
    Snippet {
        label: "until-string-empty",
        about: "until with string comparison (has [z]ero length)",
        body: "until [[ -z \"${1:expression}\" ]]; do\n\
            \t${2:command ...}\n\
            done",
    },
    Snippet {
        label: "until-string-not-empty",
        about: "until with string comparison ([n]ot empty)",
        body: "until [[ -n \"${1:expression}\" ]]; do\n\
            \t${2:command ...}\n\
            done",
    },
    Snippet {
        label: "until-defined",
        about: "until with variable existence check",
        body: "until [[ -n \"\\${${1:variable}+x}\" ]]; do\n\
            \t${2:command ...}\n\
            done",
    },
    Snippet {
        label: "until-not-defined",
        about: "until with variable existence check",
        body: "until [[ -z \"\\${${1:variable}+x}\" ]]; do\n\
            \t${2:command ...}\n\
            done",
    },
    Snippet {
        label: "for",
        about: "for operator",
        body: "for ${1:item} in ${2:expression}; do\n\
            \t${3:command ...}\n\
            done",
    },
    Snippet {
        label: "for-range",
        about: "for with range",
        body: "for ${1:item} in \\$(seq ${2:from} ${3:to}); do\n\
            \t${4:command ...}\n\
            done",
    },
    Snippet {
        label: "for-stepped-range",
        about: "for with stepped range",
        body: "for ${1:item} in \\$(seq ${2:from} ${3:step} ${4:to}); do\n\
            \t${5:command ...}\n\
            done",
    },
    Snippet {
        label: "for-files",
        about: "for with files",
        body: "for ${1:item} in *.${2:extension}; do\n\
            \t${3:command ...}\n\
            done",
    },
    Snippet {
        label: "case",
        about: "case operator",
        body: "case \"${1:expression}\" in\n\
            \t${2:pattern})\n\
            \t\t${3:command ...}\n\
            \t\t;;\n\
            \t*)\n\
            \t\t${4:command ...}\n\
            \t\t;;\n\
            esac",
    },
    Snippet {
        label: "function",
        about: "function definition",
        body: "${1:name}() {\n\
            \t${2:command ...}\n\
            }",
    },
    Snippet {
        label: "documentation",
        about: "documentation definition",
        body: "# ${1:function_name} ${2:function_parameters}\n\
            # ${3:function_description}\n\
            #\n\
            # Output:\n\
            #   ${4:function_output}\n\
            #\n\
            # Return:\n\
            # - ${5:0} when ${6:all parameters are correct}\n\
            # - ${7:1} ${8:otherwise}",
    },
    Snippet {
        label: "block",
        about: "block",
        body: "{\n\
            \t${1:command ...}\n\
            }",
    },
    Snippet {
        label: "block-redirected",
        about: "block redirected",
        body: "{\n\
            \t${1:command ...}\n\
            } > ${2:file}",
    },
    Snippet {
        label: "block-stderr-redirected",
        about: "block stderr redirected",
        body: "{\n\
            \t${1:command ...}\n\
            } 2> ${2:file}",
    },
    Snippet {
        label: "variable",
        about: "variable",
        body: "declare ${1:variable}=${2:value}",
    },
    Snippet {
        label: "variable-index",
        about: "variable index",
        body: "${1:variable}[${2:index}]=${3:value}",
    },
    Snippet {
        label: "variable-append",
        about: "variable append",
        body: "${1:variable}+=${2:value}",
    },
    Snippet {
        label: "variable-prepend",
        about: "variable-prepend",
        body: "${1:variable}=${2:value}\\$$1",
    },
    Snippet {
        label: "if-unset-or-null",
        about: "if unset or null",
        body: "\"\\${${1:variable}:-${2:default}}\"",
    },
    Snippet {
        label: "if-unset",
        about: "if unset",
        body: "\"\\${${1:variable}-${2:default}}\"",
    },
    Snippet {
        label: "set-if-unset-or-null",
        about: "set if unset or null",
        body: "\"\\${${1:variable}:=${2:default}}\"",
    },
    Snippet {
        label: "set-if-unset",
        about: "set if unset",
        body: "\"\\${${1:variable}=${2:default}}\"",
    },
    Snippet {
        label: "error-if-unset-or-null",
        about: "error if unset or null",
        body: "\"\\${${1:variable}:?${2:error_message}}\"",
    },
    Snippet {
        label: "error-if-unset",
        about: "error if unset",
        body: "\"\\${${1:variable}?${2:error_message}}\"",
    },
    Snippet {
        label: "if-set-or-not-null",
        about: "if set or not null",
        body: "\"\\${${1:variable}:+${2:alternative}}\"",
    },
    Snippet {
        label: "if-set",
        about: "if set",
        body: "\"\\${${1:variable}+${2:alternative}}\"",
    },
    Snippet {
        label: "string-remove-leading",
        about: "string shortest leading replacement",
        body: "\"\\${${1:variable}#${2:pattern}}\"",
    },
    Snippet {
        label: "string-remove-trailing",
        about: "string shortest trailing replacement",
        body: "\"\\${${1:variable}%${2:pattern}}\"",
    },
    Snippet {
        label: "string-match",
        about: "string filtering",
        body: "sed ${1|-E -n,--regexp-extended --quiet|} '/${2:pattern}/p'",
    },
    Snippet {
        label: "string-replace",
        about: "string replacement",
        body: "sed ${1|-E,--regexp-extended|} 's/${2:pattern}/${3:replacement}/'",
    },
    Snippet {
        label: "string-replace-all",
        about: "string replacement",
        body: "sed ${1|-E,--regexp-extended|} 's/${2:pattern}/${3:replacement}/g'",
    },
    Snippet {
        label: "string-transliterate",
        about: "string transliterate",
        body: "sed ${1|-E,--regexp-extended|} 'y/${2:source-characters}/${3:replacement-characters}/'",
    },
    Snippet {
        label: "file-print",
        about: "file print",
        body: "sed '' ${1:file}",
    },
    Snippet {
        label: "file-read",
        about: "file read",
        body: "sed ${1|-E,--regexp-extended|} ':${2:x} N $! b$2 ${3:command}' ${4:file}",
    },
    Snippet {
        label: "skip-first",
        about: "skip first",
        body: "tail ${1|-n,-c,--lines,--bytes|} +${2:count}",
    },
    Snippet {
        label: "skip-last",
        about: "skip last",
        body: "head ${1|-n,-c,--lines,--bytes|} -${2:count}",
    },
    Snippet {
        label: "take-first",
        about: "take first",
        body: "head ${1|-n,-c,--lines,--bytes|} ${2:count}",
    },
    Snippet {
        label: "take-last",
        about: "take last",
        body: "tail ${1|-n,-c,--lines,--bytes|} ${2:count}",
    },
    Snippet {
        label: "take-range",
        about: "take range",
        body: "sed ${1|-n,--quiet|} '${2:from},${3:to}p'",
    },
    Snippet {
        label: "take-stepped-range",
        about: "take stepped range",
        body: "sed ${1|-n,--quiet|} '${2:from},${3:to}p' | sed $1 '1~${4:step}p'",
    },
    Snippet {
        label: "json-print",
        about: "json print",
        body: "jq '.${1:node}' ${2:file}",
    },
    Snippet {
        label: "device",
        about: "device",
        body: "/dev/${1|null,stdin,stdout,stderr|}",
    },
    Snippet {
        label: "completion definition",
        about: "completion",
        body: "_$1_completions()\n\
            {\n\
            \treadarray -t COMPREPLY < <(compgen -W \"-h --help -v --version\" \"\\${COMP_WORDS[1]}\")\n\
            }\n\
            \n\
            complete -F _$1_completions ${1:command}",
    },
    Snippet {
        label: "comment definition",
        about: "comment",
        body: "# ${1:description}",
    },
];
