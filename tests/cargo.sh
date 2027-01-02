#!/usr/bin/env bash
# Everything that "cargo test" runs, but eight test programs side by side. cargo runs one after the other.
#
# Usage: tests/cargo.sh [OPTION OF CARGO]...    such as --locked or -p pefleet-kernel
#   To choose tests, or for options behind --, call cargo itself.
# Requires jq. Fails if a program fails or does not build, and runs the others to their end.
set -uo pipefail

# One program, as cargo would run it: from the top of its package. One line says how it went
if [ "${1:-}" = --one ]; then
  out="$2"; name="$3"; manifest="$4"; program="$5"; began=$SECONDS
  cd "$(dirname "$manifest")" || exit 1
  file="$out/$(basename "$program")"; result=ok
  "$program" > "$file.unfinished" 2>&1 || result=FAILED
  mv "$file.unfinished" "$file"
  echo "$result $name, $((SECONDS - began)) s" | tee -a "$out/results"
  [ "$result" = ok ]; exit
fi

for word in "$@"; do
  case "$word" in --|--test*|--lib|--bin*|--example*|--bench*|--all-targets|--doc)
    echo "tests/cargo.sh runs all tests of a crate. For $word, call cargo test" >&2; exit 2 ;;
  esac
done
cd "$(dirname "$0")/.." || exit 1
command -v jq >/dev/null || { echo "jq is required" >&2; exit 2; }
"$BASH" tests/check-tmpdir.sh "${TMPDIR:-/tmp}" || exit 1
out=$(mktemp -d "${TMPDIR:-/tmp}/pefleet-cargo.XXXXXX") || exit 1
trap 'rm -rf "${out:?}"' EXIT

cargo test --no-run --message-format=json-render-diagnostics "$@" > "$out/built.json" || exit 1
jq -r 'select(.executable and .profile.test) | "\(.target.name) (\(.target.kind[0]))", .manifest_path, .executable' \
  "$out/built.json" > "$out/programs" || exit 1
[ -s "$out/programs" ] || { echo "cargo has built no tests" >&2; exit 1; }
tr '\n' '\0' < "$out/programs" > "$out/arguments"

# On macOS, /usr/bin/git only looks up the real one and starts it. Use the real one directly
if [ "$(command -v git)" = /usr/bin/git ] && real=$(xcrun -f git 2>/dev/null) && [ -x "$real" ]; then
  # Keep Xcode's other tools (in particular python3) off the front of PATH.
  mkdir "$out/git-bin" && ln -s "$real" "$out/git-bin/git" || exit 1
  PATH="$out/git-bin:$PATH"
fi

# The scripts have to work with the bash of macOS, and tests start them with the one that is first in PATH. CI does the same
if [ "$(uname -s)" = Darwin ]; then
  mkdir "$out/bash-3.2" && ln -s /bin/bash "$out/bash-3.2/bash" || exit 1
  PATH="$out/bash-3.2:$PATH"
fi

# Git knows nobody here, as on the Linux machines of CI. Otherwise it takes the name of the person or makes one up, and a
# test that gives git no name fails only there.
printf '[user]\n\tuseConfigOnly = true\n' > "$out/gitconfig" || exit 1
nobody=(env -u GIT_AUTHOR_NAME -u GIT_AUTHOR_EMAIL -u GIT_COMMITTER_NAME -u GIT_COMMITTER_EMAIL -u EMAIL
  -u GIT_CONFIG_COUNT -u GIT_CONFIG_PARAMETERS
  GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL="$out/gitconfig")

# The programs are a process group of their own, so that none is left over if this script is told to end. What the
# unfinished ones have said then shows which test gave no answer.
set -m
"${nobody[@]}" xargs -0 -n 3 -P 8 "$BASH" "$PWD/tests/cargo.sh" --one "$out" < "$out/arguments" &
programs=$!
set +m
# shellcheck disable=SC2329  # the traps call it
stopped() {
  trap '' INT TERM HUP
  kill -TERM -- "-$programs" 2>/dev/null; wait "$programs" 2>/dev/null
  echo "--- stopped. These had not ended:"
  tail -n 20 "$out"/*.unfinished 2>/dev/null
  exit "$1"
}
trap 'stopped 130' INT; trap 'stopped 143' TERM; trap 'stopped 129' HUP
failed=0
wait "$programs" || failed=1
trap - INT TERM HUP

# Only cargo can run the examples in comments
cargo test --doc "$@" > "$out/doc" 2>&1 || { failed=1; echo "FAILED examples in comments" | tee -a "$out/results"; }
while read -r _ && read -r _ && read -r program; do cat "$out/$(basename "$program")"; done < "$out/programs"
cat "$out/doc"
echo "---"
grep '^FAILED' "$out/results"
if [ "$failed" -eq 0 ]; then echo "all test programs passed, $SECONDS s"; else echo "not all test programs passed, $SECONDS s"; fi
exit "$failed"
