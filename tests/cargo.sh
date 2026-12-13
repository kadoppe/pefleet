#!/usr/bin/env bash
# Everything that "cargo test" runs, but four test programs side by side. cargo runs one after the other.
#
# Usage: tests/cargo.sh [OPTION OF CARGO]...    such as --locked or -p pefleet-kernel
#   For some tests by name, call cargo itself.
# Requires jq. Fails if a program fails or does not build, and runs the others to their end.
set -uo pipefail

# One program, as cargo would run it: from the top of its package. Its output gets to a file in OUT, and one line says how it went
if [ "${1:-}" = --one ]; then
  OUT="$2"; name="$3"; manifest="$4"; program="$5"; began=$SECONDS
  cd "$(dirname "$manifest")" || exit 1
  result=ok
  "$program" > "$OUT/$(basename "$program")" 2>&1 || result=FAILED
  echo "$result $name, $((SECONDS - began)) s" | tee -a "$OUT/results"
  [ "$result" = ok ]; exit
fi

cd "$(dirname "$0")/.." || exit 1
command -v jq >/dev/null || { echo "jq is required" >&2; exit 2; }
OUT=$(mktemp -d "${TMPDIR:-/tmp}/pefleet-cargo.XXXXXX") || exit 1
trap 'rm -rf "${OUT:?}"' EXIT

cargo test --no-run --message-format=json-render-diagnostics "$@" > "$OUT/built.json" || exit 1
jq -r 'select(.executable and .profile.test) | .target.name, .manifest_path, .executable' "$OUT/built.json" > "$OUT/programs" || exit 1
[ -s "$OUT/programs" ] || { echo "cargo has built no tests" >&2; exit 1; }

# On macOS, /usr/bin/git only looks up the real one and starts it. tests/run.sh does the same and says more
if [ "$(command -v git)" = /usr/bin/git ] && real=$(xcrun -f git 2>/dev/null) && [ -x "$real" ]; then
  PATH="$(dirname "$real"):$PATH"
fi

failed=0
tr '\n' '\0' < "$OUT/programs" | xargs -0 -n 3 -P 4 "$BASH" "$PWD/tests/cargo.sh" --one "$OUT" || failed=1
# Only cargo can run the examples in comments
cargo test --doc "$@" > "$OUT/doc" 2>&1 || { failed=1; echo "FAILED examples in comments" | tee -a "$OUT/results"; }
while read -r _ && read -r _ && read -r program; do cat "$OUT/$(basename "$program")"; done < "$OUT/programs"
cat "$OUT/doc"
echo "---"
grep '^FAILED' "$OUT/results"
[ "$failed" -eq 0 ] && echo "all test programs passed, $SECONDS s" || echo "not all test programs passed, $SECONDS s"
exit "$failed"
