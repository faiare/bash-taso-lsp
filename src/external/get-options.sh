# Ported from bash-language-server (MIT, Copyright (c) 2018 Mads Hartmann): server/src/get-options.sh @ e80ae931e3c85188594d8c2600036d62d3dec245
#
# Usage: bash --noprofile --norc -c "$(cat get-options.sh)" bash <command> <word>
#
# Prints the options bash-completion offers for <word>, each followed by a tab.

# bash-completion can run the command. Reject paths and shell syntax before
# loading anything.
if [[ ! "$1" =~ ^[A-Za-z0-9_][A-Za-z0-9_.+-]*$ ]]
then
	exit 1
fi

# Work in an empty directory, so that relative PATH entries and project
# configuration have no effect. It is removed on success and on failure.
cd / || exit 1
safe_dir="$(mktemp -d "${TMPDIR:-/tmp}/bash-taso-lsp.XXXXXXXXXX")" || exit 1
# A relative TMPDIR was resolved at /.
if [[ "$safe_dir" != /* ]]
then
	safe_dir="/$safe_dir"
fi
trap 'rm -rf -- "$safe_dir"' EXIT
cd "$safe_dir" || exit 1

if COMPLETIONSDIR="$(pkg-config --variable=completionsdir bash-completion)"
then
	COMPLETIONSRC="$(dirname "$COMPLETIONSDIR")/bash_completion"
elif [ "$(uname -s)" = "Darwin" ]
then
	COMPLETIONSRC="$(brew --prefix)/etc/bash_completion" || exit 1
else
	COMPLETIONSRC="${PREFIX:-/usr}/share/bash-completion/bash_completion"
fi

if [ ! -r "$COMPLETIONSRC" ]
then
	exit 1
fi

source "$COMPLETIONSRC"

COMP_LINE="$*"
COMP_WORDS=("$@")
COMP_CWORD="${#COMP_WORDS[@]}"
((COMP_CWORD--))
COMP_POINT="${#COMP_LINE}"
COMP_WORDBREAKS='"'"'><=;|&(:"

_command_offset 0 2> /dev/null

# Off by default: _longopt runs the command to read its --help.
if (( ${#COMPREPLY[@]} == 0 )) && [ "$BASH_LSP_COMPLETE_LONGOPTS" = 1 ]
then
	_longopt "${COMP_WORDS[0]}"
fi

printf "%s\t" "${COMPREPLY[@]}"
