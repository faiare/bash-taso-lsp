. ./lib/log.sh
DEFAULT_TARGET=/tmp/target
export DEFAULT_TARGET
declare -A OWNERS=([web]=alice [db]=bob)
: "${RETRIES:=3}"

read_config() {
  local line key value
  while IFS='=' read -r key value; do
    [ -n "$key" ] || continue
    OWNERS[$key]=$value
  done < "$1"
  log_info "read ${#OWNERS[@]} owners"
}
