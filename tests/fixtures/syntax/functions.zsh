#!/bin/zsh
autoload -Uz compinit
typeset -A colors=(red 31 green 32)
paint() { print -P "%F{$1}$2%f" }
for key value in ${(kv)colors}; do paint $key $value; done
