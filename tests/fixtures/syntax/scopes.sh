value=outer
outer() {
  local value=inner
  helper() {
    value=changed
    echo "$value"
  }
  helper
  echo "$value"
}
later() { defined_later; }
defined_later() {
  declare -g global_value=1
  typeset own=2
  echo "$global_value" $own $value
}
(
  value=subshell
  echo "$value"
)
echo "$value" | while read -r line; do last=$line; done
outer
later
echo $value $last
