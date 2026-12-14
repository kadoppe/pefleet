#!/usr/bin/env bash
# Is every file that stands for somebody who uses pefleet still as it was in the newest release? docs/STABILITY.md has
# the promise behind this. The files are in crates/pefleet/tests/promised/, and the tests there say whether they still
# work. So if one has changed since, nobody knows whether the old form does.
# Asks "origin" for its newest tag and fetches that one alone, so it needs the network. Your repository stays as it is.
# Usage: packaging/promised.sh
set -euo pipefail

[ $# = 0 ] || { echo "usage: packaging/promised.sh" >&2; exit 2; }
cd "$(dirname "$0")/.."
dir=crates/pefleet/tests/promised

# A version before a release, such as v1.2.3-rc.1, is there to find mistakes, so it does not count.
tags=$(git ls-remote --tags --refs --sort=-version:refname origin 'v[0-9]*')
tags=$(sed '/-/d' <<<"$tags")
if [ -z "$tags" ]; then
  echo "There is no release yet, so every file can change"
  exit 0
fi
newest=${tags%%$'\n'*}; ref=${newest#*$'\t'}; tag=${ref#refs/tags/}

before=${tag#v}; before=${before%%.*}
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
now=${version%%.*}
[[ "$before" =~ ^[0-9]+$ && "$now" =~ ^[0-9]+$ ]] \
  || { echo "cannot compare the version \"$version\" in Cargo.toml with $tag" >&2; exit 1; }
if [ "$before" -ge 1 ] && [ "$now" -gt "$before" ]; then
  echo "The promise of $tag ends with $version, so every file can change"
  exit 0
fi

# Into a repository of its own: a fetch with --depth would cut off the history of this one.
url=$(git remote get-url origin)
# In a hook, git has told its children about this repository, also which index to write.
while IFS= read -r name; do unset "$name"; done < <(git rev-parse --local-env-vars)
tmp=$(mktemp -d "${TMPDIR:-/tmp}/pefleet-promised.XXXXXX")
trap 'rm -rf "${tmp:?}"' EXIT
git init --quiet --bare "$tmp"
git --git-dir="$tmp" fetch --quiet --no-tags --depth 1 "$url" "$ref:$ref"
git --git-dir="$tmp" read-tree "$ref"

# The files as they are here, also if that is not committed. New ones are no difference to the release.
changed=$(git --git-dir="$tmp" --work-tree="$PWD" -c core.bare=false -c core.fileMode=false -c core.autocrlf=false \
  diff --no-ext-diff --no-renames --name-status -- "$dir")
if [ -n "$changed" ]; then
  {
    echo "These files were in $tag, and stand for people whose scripts have to go on working:"
    while IFS=$'\t' read -r how file; do
      case "$how" in D) how="is gone" ;; *) how="has changed" ;; esac
      echo "  $file $how"
    done <<<"$changed"
    echo "Take them back as they were in $tag, or merge main if your branch is older. If there is a new form, put it into a new file beside them."
  } >&2
  exit 1
fi
echo "Nothing that was promised in $tag has changed"
