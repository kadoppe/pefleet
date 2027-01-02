#!/usr/bin/env bash
# One workspace per commit, on two Macs. No GitHub token in these steps.
set -euo pipefail
role=$1
tmp=$(mktemp -d)
trap 'rm -r "${tmp:?}"' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
case "$role" in
  ci-*) options=(--locked) ;;
  *) options=(--locked --target aarch64-apple-darwin) ;;
esac
check() {
  cargo test "${options[@]}" --no-fail-fast "$@"
}

# The two CI jobs must see the same tests and agree on which are ignored.
# On e33dfe49 wait:: took about 150s, bringing core close to the other leg.
inventory() {
  check -p pefleet --test outside -- --list --format terse "$@" |
    LC_ALL=C awk '
      !/^[[:alnum:]_]+(::[[:alnum:]_]+)*: test$/ || seen[$1]++ {exit 1}
      {sub(/: test$/, ""); print}' | LC_ALL=C sort
}
partition() {
  inventory > "$tmp/all"
  inventory --ignored > "$tmp/ignored"
  grep '^wait::' "$tmp/all" > "$tmp/ci-wait"
  grep -v '^wait::' "$tmp/all" > "$tmp/ci-outside"
  names=()
  while IFS= read -r name; do names+=("$name"); done < "$tmp/$role"
  check -p pefleet --test outside -- --format pretty --exact "${names[@]}" | tee "$tmp/log"
  awk '/^test .* \.\.\. (ok$|ignored)/ {print $2, $4}' "$tmp/log" | tr -d ',' | LC_ALL=C sort > "$tmp/ran"
  awk 'FILENAME == ARGV[1] {ignored[$0]=1; next}
    {print $0, ($0 in ignored ? "ignored" : "ok")}' "$tmp/ignored" "$tmp/$role" > "$tmp/expected"
  diff -u "$tmp/expected" "$tmp/ran"
  digest=$({ cat "$tmp/all"; echo --ignored; cat "$tmp/ignored"; } | shasum -a 256)
  echo "inventory=${digest%% *}" >> "$GITHUB_OUTPUT"
}

# Continue after ordinary failures, but never start another group on a signal.
record_failure() {
  if [ "$1" -ge 128 ]; then exit "$1"; fi
  failed=1
}
core() {
  # Cargo selects integration targets by name across packages. The two
  # outside targets must be selected separately. Stop on a new test kind.
  cargo metadata --locked --no-deps --format-version 1 | jq -e '
    [.packages[] | .name as $p | .targets[] | select(.test) |
      if .kind == ["test"] then [$p,.name]
      elif .kind == ["lib"] or .kind == ["bin"] then empty
      else error("unassigned test target") end] | sort ==
    [["pefleet","fork"],["pefleet","outside"],["pefleet","panics"],["pefleet","parts"],
     ["pefleet-extensions","outside"],["pefleet-kernel","invariants"],["pefleet-kernel","spec"]]' >/dev/null
  cargo build "${options[@]}" -p pefleet-extensions
  failed=0
  check --workspace --lib --bins --test fork --test panics --test parts --test invariants --test spec || record_failure "$?"
  check --workspace --doc || record_failure "$?"
  cargo build "${options[@]}" --workspace --examples --profile test || record_failure "$?"
  if [ "$role" = ci-core ]; then
    check -p pefleet-extensions --test outside || record_failure "$?"
  fi
  return "$failed"
}

case "$role" in
  ci-core|candidate-core) core ;;
  ci-wait|ci-outside)
    if [ "$role" = ci-outside ]; then cargo build "${options[@]}" -p pefleet-extensions; fi
    partition ;;
  candidate-outside)
    cargo build "${options[@]}" -p pefleet-extensions
    # Preserve --no-fail-fast across programs. A failed step cannot
    # produce a receipt or reach the workflow's later probe and fallback.
    check -p pefleet --test outside || {
      record_failure "$?"
      check -p pefleet-extensions --test outside
      exit "$failed"
    } ;;
  remaining) check -p pefleet-extensions --test outside ;;
  matched)
    check -p pefleet-extensions --test outside -- start:: | tee "$tmp/log"
    grep -Fxq 'test start::the_program_says_its_version_and_refuses_an_unknown_name ... ok' "$tmp/log"
    [ "$(grep -c '^test start::.* \.\.\. ok$' "$tmp/log")" = 7 ] ;;
  *) exit 2 ;;
esac
