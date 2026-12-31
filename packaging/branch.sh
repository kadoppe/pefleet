#!/usr/bin/env bash
# Let a branch on GitHub begin at a commit, whatever it was before. Without a commit, the branch goes away.
# Usage: GITHUB_REPOSITORY=owner/name packaging/branch.sh <branch> [commit]
set -euo pipefail

# What is on a branch of people would be lost
if [ $# -eq 3 ] && [ "$1" = release/next ] && [ "$2" = --delete ] && [[ "$3" =~ ^[0-9a-f]{40}$ ]]; then
  cd "$(dirname "$0")/.."
  # An older rerun must not remove a newer candidate.
  git -c credential.helper= -c 'credential.helper=!gh auth git-credential' push \
    --force-with-lease="refs/heads/$1:$3" "https://github.com/${GITHUB_REPOSITORY:?}.git" ":refs/heads/$1"
  exit 0
fi
[ $# -ge 1 ] && [ $# -le 2 ] && [[ "$1" =~ ^release/[a-z]+$ ]] && [[ "${2-0}" =~ ^[0-9a-f]+$ ]] \
  || { echo "usage: packaging/branch.sh <branch that begins with release/> [commit]" >&2; exit 2; }
branch="$1" commit="${2:-}"
cd "$(dirname "$0")/.."
. packaging/github.sh

# GitHub also answers with the branches that only begin like this
now=$(ask "$repository/git/matching-refs/heads/$branch" --jq ".[] | select(.ref == \"refs/heads/$branch\") | .object.sha")
if [ -z "$commit" ]; then
  [ -z "$now" ] || ask "$repository/git/refs/heads/$branch" --method DELETE > /dev/null
elif [ -z "$now" ]; then
  ask "$repository/git/refs" --method POST -f "ref=refs/heads/$branch" -f "sha=$commit" > /dev/null
else
  ask "$repository/git/refs/heads/$branch" --method PATCH -f "sha=$commit" -F force=true > /dev/null
fi
