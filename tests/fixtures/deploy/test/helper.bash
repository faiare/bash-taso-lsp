# 試験ごとのディレクトリ。
make_work() {
  local work
  work=$(mktemp -d)
  echo a > "$work/a"
  echo "$work"
}
