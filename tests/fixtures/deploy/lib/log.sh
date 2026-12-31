# 記録の関数。
LOG_LEVEL=${LOG_LEVEL:-info}

# 1 行を、時刻を付けて書く。
log() {
  local level=$1
  shift
  printf '%s %s %s\n' "$(date +%H:%M:%S)" "$level" "$*" >&2
}

log_info() { log info "$@"; }

# 理由を書いて終わる。
die() {
  log error "$@"
  exit 1
}
