#!/usr/bin/env bash
# The complete Mac test job, or its disjoint parts. No GitHub token here.
set -euo pipefail
target=aarch64-apple-darwin
check() {
  cargo test "$@" --locked --no-fail-fast --target "$target"
}
case "$1" in
  full) check --workspace ;;
  first)
    # pefleet's tests need the other executable beside it.
    cargo build -p pefleet-extensions --locked --target "$target"
    failed=0
    check --workspace --exclude pefleet-extensions || failed=1
    check -p pefleet-extensions --bin pefleet-extensions || failed=1
    exit "$failed" ;;
  remaining) check -p pefleet-extensions --test outside ;;
  matched)
    log=$(mktemp)
    trap 'rm -f "${log:?}"' EXIT
    cargo test -p pefleet-extensions --test outside --locked --no-fail-fast --target "$target" start:: |
      tee "$log"
    grep -Fxq 'test start::the_program_says_its_version_and_refuses_an_unknown_name ... ok' "$log" ;;
  *) exit 2 ;;
esac
