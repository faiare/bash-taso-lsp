#!/usr/bin/env bats
load helper

setup() {
  work=$(make_work)
}

@test "a file is copied" {
  run deploy -t "$work" "$work/a"
  [ "$status" -eq 0 ]
}
