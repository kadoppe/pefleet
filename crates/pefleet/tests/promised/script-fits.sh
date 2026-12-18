#!/usr/bin/env bash
# What somebody automates who keeps a policy for new goals: "add" with the reason why a goal fits it.
set -uo pipefail

fail() { echo "script-fits.sh: $*" >&2; exit 1; }
did() { pefleet "$@" || fail "this has failed: pefleet $*"; }
refused() { ! pefleet "$@" || fail "this was not refused: pefleet $*"; }

did init
home=$(pefleet check | sed -n 's/^OK: //p')
[ -n "$home" ] || fail "check does not say where the queue is"
printf '%s\n' "Only the new importer." > "$home/policy.md" || fail "cannot write the policy"
refused add search "Add search."
did add import "Finish the importer." --fits "it is the importer"
pefleet state --span 1h | jq -e '.goals[] | select(.goal == "import") | .fits == "it is the importer"' > /dev/null ||
  fail "import does not keep its reason"
echo "script-fits.sh: all is well"
