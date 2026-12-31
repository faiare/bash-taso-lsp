#!/bin/bash
# shellcheck disable=SC2154
shopt -s extglob

function with_keyword {
  echo "$1"
}
function with_both() { :; }
in_subshell() (
  inner=1
  echo "$inner"
)

array=(one "two three" [5]=six)
array+=(seven)
echo "${array[@]}" "${#array[@]}" "${array[0]}" "${!array[@]}"

name=value
echo "${name:-default}" "${name:=set}" "${name:+other}" "${name:?message}"
echo "${name#v}" "${name##*a}" "${name%e}" "${name%%l*}" "${name/a/b}" "${name//a/b}"
echo "${name^}" "${name^^}" "${name,,}" "${name:1:2}" "${!name}"
echo 'single' $'ansi\n' "double \"quoted\" \$name $(echo "nested $(echo "$name")")" `echo old`

for ((i = 0; i < 10; i++)); do
  ((i % 2 == 0)) && continue
  let "total += i"
done
for item in "${array[@]}"; do echo "$item"; done
select choice in a b; do break; done
until [ -z "$name" ]; do name=; done

if [[ $name =~ ^[a-z]+$ && -f file || ! -d dir ]]; then
  echo yes
elif test -n "$name"; then
  echo maybe
else
  echo no
fi

case "$name" in
  a | b) echo ab ;;
  [c-z]*) echo other ;;
  *) echo rest ;;
esac

cat <<'RAW' <<-TABS
$name は展開しない
RAW
	$name は展開する
	TABS
cat <<< "$name" > out 2>&1 &
diff <(sort a) <(sort b) | tee >(wc -l) > /dev/null
{ echo a; echo b; } 2> errors

read -r first second <<< "a b"
read -ra words <<< "$first $second"
mapfile -t lines < file
printf '%s\n' "${words[@]}" "${lines[@]}"
time sleep 0
trap 'rm -f "$name"' EXIT INT
unset name array
echo long \
  command \
  line
