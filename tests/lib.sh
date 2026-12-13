# shellcheck shell=bash
# What tests/run.sh and tests/extensions.sh share: assertions, a directory and a repository for a test, pull requests
# for tests/fake-gh, and what runs the tests. Nothing here needs pefleet.
#
# A file of tests sets ROOT (the top of this repository), reads this file, and defines its tests and
#   whole_test NAME   prepares what a test needs, with own_directory, and calls the test
# If it was started with --one, it calls one_test. Otherwise it calls collect_tests, writes a line for each run of a
# test to $TMPDIR/runs, and calls choose_tests and run_tests.
command -v jq >/dev/null || { echo "jq is required" >&2; exit 2; }

# --- Assertions ---------------------------------------------------------------
quiet() { "$@" >/dev/null 2>&1; }
fail() { echo "  NG: $*"; exit 1; }
eq() { [ "$1" = "$2" ] || fail "${3:-wrong value}: expected '$1', got '$2'"; }
ok() { "$@" || fail "should succeed: $*"; }
ng() { if "$@"; then fail "should fail: $*"; fi; }
has() { case "$1" in *"$2"*) ;; *) fail "${3:-missing text}: '$2' is not in '$1'" ;; esac; }
# What a command has answered whose output is in OUT and whose exit code is in RC. $1: the code, $2: a part of the output
answers() { eq "$1" "$RC" "exit code ($OUT)"; [ -z "${2:-}" ] || has "$OUT" "$2"; }

# --- The environment of a test ------------------------------------------------
# Each test runs in a subshell with a temporary directory T of its own as the working directory. The stand-ins keep
# their state in STUB.
own_directory() {
  T=$(mktemp -d "${TMPDIR:-/tmp}/pefleet-test.XXXXXX") || exit 1
  T=$(cd "$T" && pwd -P)
  cd "$T" || exit 1
  # Settings from outside, or from a check in which this suite runs, must not count
  # shellcheck disable=SC2086
  unset ${!PEFLEET_@}
  # git finds no repository above this directory, wherever TMPDIR is. One at its top would be found
  export GIT_CEILING_DIRECTORIES="${T%/*}"
  export STUB="$T/stub"; mkdir "$STUB"
}

# Create a git repository $T/repo with one commit and move into it. Worktrees belong into WT.
# No git config files are read, so that the settings of the user (signing, hooks) cannot interfere.
repository() {
  export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
  export GIT_AUTHOR_NAME=pefleet-test GIT_AUTHOR_EMAIL=test@example.invalid
  export GIT_COMMITTER_NAME=pefleet-test GIT_COMMITTER_EMAIL=test@example.invalid
  mkdir -p "$T/repo/sub" && cd "$T/repo" || exit 1
  git init -q -b main . && echo base > README.txt && echo x > sub/keep.txt
  git add -A && git commit -q -m "initial"
  # shellcheck disable=SC2034  # for the tests
  WT="$T/repo.worktrees"
}
tip() { git -C "$T/repo" rev-parse "$1"; }

# --- Pull requests ------------------------------------------------------------
# The segments of a split, as a worker describes them in the state directory S, and what tests/fake-gh knows of GitHub
segment() { jq -n --arg n "$1" --arg b "$2" --arg base "$3" '{name: $n, branch: $b, base: $base, releasable_why: "w"}'; }
segments() { printf '%s\n' "$@" | jq -s '{segments: .}' > "$S/segments.json"; }
# $1 branch, $2 number, $3 state, $4 body
pull() {
  [ -e "$STUB/gh.json" ] || echo '[]' > "$STUB/gh.json"
  jq --arg b "$1" --arg u "https://github.invalid/pull/$2" --arg s "${3:-OPEN}" --arg body "${4:-}" --arg oid "$(git rev-parse "$1")" \
    '. + [{branch: $b, url: $u, state: $s, isDraft: true, headRefOid: $oid, baseRefName: "main", body: $body}]' "$STUB/gh.json" > "$T/gh" && mv "$T/gh" "$STUB/gh.json"
}
# Change a pull request. $1: number, $2: jq filter
change_pull() { jq "map(if (.url | endswith(\"/$1\")) then $2 else . end)" "$STUB/gh.json" > "$T/gh" && mv "$T/gh" "$STUB/gh.json"; }
# The prs.json that github/pr would write for the pull requests as they are now
write_prs() { jq 'map({branch, url, state, isDraft, headRefOid, baseRefName})' "$STUB/gh.json" > "$S/prs.json"; }
# A check of a pull request. $1: name, $2: conclusion (empty: still running), $3: start, $4: event
check_run() {
  jq -cn --arg n "$1" --arg c "$2" --arg s "${3:-2026-01-01T00:00:00Z}" --arg e "${4:-pull_request}" \
    '{__typename: "CheckRun", name: $n, status: (if $c == "" then "IN_PROGRESS" else "COMPLETED" end), conclusion: (if $c == "" then null else $c end),
      startedAt: $s, detailsUrl: "https://ci.invalid/\($n)", checkSuite: {workflowRun: {event: $e, workflow: {name: "w"}}}}'
}
# Give a pull request checks. $1: number, $2...: checks
set_checks() { local n="$1"; shift; change_pull "$n" ".checks = [$(IFS=,; echo "$*")]"; }

# --- Running the tests --------------------------------------------------------
# Each test runs in a process of its own, so that several can run at the same time. $1: the test, $2: its title
one_test() {
  local out rc TIMEFORMAT="%R $2"
  # "time" writes one line, and everything the test prints is in $out
  { time out=$( ( whole_test "$1" ) 2>&1 ); rc=$?; } 2>> "${TMPDIR:-/tmp}/times"
  # shellcheck disable=SC2001  # it puts spaces before each line
  if [ "$rc" -eq 0 ]; then printf 'ok    %s\n' "$2"
  else printf 'FAIL  %s\n%s\n' "$2" "$(sed 's/^/      /' <<<"$out")"; fi
}

# Set TMPDIR to a directory for this run, which is removed at the end, and write the names of all tests to names in it
collect_tests() {
  export TMPDIR; TMPDIR=$(mktemp -d "${TMPDIR:-/tmp}/pefleet-tests.XXXXXX") || exit 1
  trap 'rm -rf "${TMPDIR:?}"' EXIT
  declare -F | awk '$3 ~ /test_/ {print $3}' > "$TMPDIR/names"
}

# Choose the lines of the file runs that have one of these parts in the name of the test. Such a line has the name and
# whatever else one run of it needs.
choose_tests() {
  local part parts=()
  [ $# -gt 0 ] || set -- ""   # every name contains the empty part
  for part in "$@"; do
    grep -q -F -- "$part" "$TMPDIR/names" || { echo "no test matches: $part" >&2; exit 2; }
    parts+=(-e "$part")
  done
  # Only the names count, and not what is behind them
  cut -d ' ' -f 1 "$TMPDIR/runs" | grep -n -F "${parts[@]}" | cut -d : -f 1 > "$TMPDIR/lines"
  awk 'NR == FNR { chosen[$1]; next } FNR in chosen' "$TMPDIR/lines" "$TMPDIR/runs" > "$TMPDIR/selected"
  [ -s "$TMPDIR/selected" ] || { echo "no test of this group matches: $*" >&2; exit 2; }
}

# Run what was chosen, and fail if a test does. Each line becomes the arguments behind --one.
# $1: what the result says about the tests, $2: how many of the slowest to list
run_tests() {
  local real cores jobs n_failed n_passed n_lost cpu limit slow
  # On macOS, /usr/bin/git only looks up the real one and starts it. That doubles the cost of every call.
  # A link to the real one would not do: git finds its other files from the path by which it was started
  if [ "$(command -v git)" = /usr/bin/git ] && real=$(xcrun -f git 2>/dev/null) && [ -x "$real" ]; then
    PATH="$(dirname "$real"):$PATH"
  fi
  cores=$(getconf _NPROCESSORS_ONLN 2>/dev/null); case "$cores" in ""|0*|*[!0-9]*) cores=8 ;; esac
  jobs="${TEST_JOBS:-$cores}"
  < "$TMPDIR/selected" xargs -P "$jobs" -L 1 "$BASH" "$0" --one | tee "$TMPDIR/results"
  n_failed=$(grep -c '^FAIL  ' "$TMPDIR/results"); n_passed=$(grep -c '^ok    ' "$TMPDIR/results")
  n_lost=$(( $(wc -l < "$TMPDIR/selected") - n_passed - n_failed ))
  echo "---"
  echo "$n_passed passed, $n_failed failed ($1)"
  [ "$n_lost" -eq 0 ] || echo "$n_lost ended without a result"
  # Not in a pipe or $( ), where times would tell about the subshell. Its second line is about the finished children
  times > "$TMPDIR/cpu"
  cpu=$(awk -F '[ms ]+' 'NR == 2 { printf "%d", ($1 + $3) * 60 + $2 + $4 }' "$TMPDIR/cpu")
  echo "$SECONDS s elapsed, $cpu s of CPU time, $jobs at a time"
  # One long test can hold up all the others. On a quiet machine none takes as long as the default
  limit="${TEST_SLOW_SECS:-15}"
  slow=$(sort -rn "$TMPDIR/times" | awk -v limit="$limit" '$1 + 0 > limit + 0 { secs = $1; sub(/^[^ ]* /, ""); printf " %s (%.1f s)", $0, secs }')
  [ -z "$slow" ] || echo "longer than $limit s, so shorten them unless the machine is busy:$slow"
  [ "$2" -eq 0 ] || sort -rn "$TMPDIR/times" | head -n "$2" | awk '{ secs = $1; sub(/^[^ ]* /, ""); printf "%6.1f s  %s\n", secs, $0 }'
  [ "$n_failed" -eq 0 ] && [ "$n_lost" -eq 0 ]
}
