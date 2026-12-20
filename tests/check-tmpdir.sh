#!/usr/bin/env bash
# A Git ceiling cannot stop the search for shipped files above a test executable.
unset CDPATH
cd -P -- "$1" || { echo "Cannot enter TMPDIR. Please unset TMPDIR or choose an existing directory." >&2; exit 1; }
dir=$PWD
while :; do
  if [ -d "$dir/.git" ] || [ -f "$dir/.git" ] ||
     { [ -d "$dir/pipelines" ] && [ -d "$dir/prompts" ] && [ -d "$dir/extensions" ]; }; then
    echo "Tests can find a checkout or shipped files above fixtures in TMPDIR." >&2
    echo "Please unset TMPDIR or choose a short directory outside checkouts. Use CARGO_TARGET_DIR for builds." >&2
    exit 1
  fi
  [ "$dir" != / ] || break
  dir=${dir%/*}
  dir=${dir:-/}
done
