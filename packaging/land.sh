#!/usr/bin/env bash
# Publish a version that was built and tested: make the draft, bring the commit into main, and publish the draft, which
# makes the tag. Nothing reaches main before the files are with GitHub. Each step looks first whether it was done, so
# after a failure, run the same again.
# Only the tested direct child of the unchanged base can land.
# RELEASE_HOLD: the reason why nothing may land, or nothing. It stops only what is not in main yet.
# Usage: GITHUB_REPOSITORY=owner/name packaging/land.sh <version> <commit> <directory>
#   The directory has the archives, the packages, SHA256SUMS and the text of the release as notes.md.
set -euo pipefail

[ $# -eq 3 ] && [[ "$1" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] && [[ "$2" =~ ^[0-9a-f]{40}$ ]] && [ -f "$3/SHA256SUMS" ] && [ -s "$3/notes.md" ] \
  || { echo "usage: packaging/land.sh <version without v> <commit, all 40 digits> <directory with the files>" >&2; exit 2; }
version="$1" commit="$2" tag="v$1"
dist=$(cd "$3" && pwd)
cd "$(dirname "$0")/.."
. packaging/github.sh
pause="${LAND_PAUSE:-5}"
again="Open this run and click on \"Re-run failed jobs\", and not on \"Re-run all jobs\"."
# Once main has the version, the draft is complete, so a person can always finish it
by_hand="If that does not help, publish the draft yourself: gh release edit $tag --draft=false --latest"
hint="$again"

# bash forgets "set -e" in a function that is part of a condition, and in $(...). So each question to GitHub that is in
# one of these has its own "|| exit 1".
tmp=$(mktemp -d)
trap 'rm -r "${tmp:?}"' EXIT

# The releases for this tag, each as its ID and "draft" or "published". There can be several drafts.
releases() {
  ask "$repository/releases?per_page=100" \
    --jq ".[] | select(.tag_name == \"$tag\") | \"\(.id) \(if .draft then \"draft\" else \"published\" end)\""
}
# Is there one of this kind?
has() { local all; all=$(releases) || exit 1; [[ "$all" = *" $1"* ]]; }
delete_drafts() {
  local all id what
  all=$(ask "$repository/releases?per_page=100" --jq ".[] | select(.tag_name == \"$tag\" and .draft and .target_commitish == \"$commit\") | \"\(.id) draft\"") || exit 1
  while read -r id what; do
    [ "$what" != draft ] || ask "$repository/releases/$id" --method DELETE
  done <<< "$all"
}
# The commit of the tag, or nothing if there is no such tag
tagged() {
  local ref
  ref=$(ask "$repository/git/matching-refs/tags/$tag" --jq ".[] | select(.ref == \"refs/tags/$tag\") | .object.sha") || exit 1
  [ -z "$ref" ] || ask "$repository/commits/$tag" --jq .sha
}

# GitHub would publish the draft for a tag that is there, wherever that is. Somebody can set it at any time.
check_tag() {
  local at
  at=$(tagged) || exit 1
  [ -z "$at" ] || [ "$at" = "$commit" ] || stop "The tag $tag is at $at, and not at $commit. This run has not published anything."
}
# Where main is, seen from the commit
compare() { ask "$repository/compare/$commit...main" --jq .status; }
in_main() { [ "$1" = identical ] || [ "$1" = ahead ]; }
workflows() { ask "$repository/contents/.github?ref=$1" --jq '.[] | select(.name == "workflows") | .sha'; }
# The token of a workflow may not make or change a release of a commit whose workflows differ from those in main, and
# nobody can allow it that. So if they have changed meanwhile, only a commit made from the new main can be released.
check_workflows() {
  local ours theirs
  ours=$(workflows "$commit") || exit 1
  theirs=$(workflows main) || exit 1
  [ "$ours" != "$theirs" ] || return 0
  delete_drafts
  stop "main has got other workflows since this run began, and GitHub then refuses to release $commit. Nothing was published, and main has no version $version. Start a new run."
}

base=$(git rev-parse HEAD)
remote="https://github.com/$GITHUB_REPOSITORY.git"
authenticated() {
  git -c credential.helper= -c 'credential.helper=!gh auth git-credential' "$@"
}
authenticated fetch --no-tags "$remote" "$commit"
[ "$(git show -s --format=%P "$commit")" = "$base" ] || stop "The release must have $base as its only parent."

check_tag
where=$(compare)
if ! in_main "$where" && ! has published; then
  [ -z "${RELEASE_HOLD:-}" ] || stop "$version does not land, because RELEASE_HOLD is set: $RELEASE_HOLD"
  check_workflows
fi

# A displaced run has no claim on another candidate's draft.
check_main() {
  local head
  head=$(ask "$repository/commits/main" --jq .sha) || exit 1
  [ "$head" != "$commit" ] || return 0
  if has published; then
    [ "$head" = "$base" ] || in_main "$1" || stop "$tag is published, but main has changed. Check the tag and main by hand."
  elif in_main "$1"; then
    stop "main has advanced beyond $commit. Check the complete draft by hand."
  elif [ "$head" != "$base" ]; then
    delete_drafts
    stop "main has changed since $base. Start a new run."
  fi
}
check_main "$where"
if ! has published; then
  drafts=$(ask "$repository/releases?per_page=100" --jq ".[] | select(.tag_name == \"$tag\" and .draft) | .target_commitish")
  [ -z "$drafts" ] || [ "$drafts" = "$commit" ] || stop "Another draft exists for $tag. Check it by hand."
fi

# A draft from before may lack files, unless main has the version already: then it is the one that was complete
if ! has published && ! { in_main "$where" && has draft; }; then
  delete_drafts
  gh release create "$tag" --repo "$GITHUB_REPOSITORY" --draft --target "$commit" --title "$tag" \
    --notes-file "$dist/notes.md" "$dist"/*.tar.gz "$dist"/*.deb "$dist/SHA256SUMS" >&2 \
    || stop "The draft of $tag could not be made. $again"
  # That took a while
  check_tag
  in_main "$where" || check_workflows
fi

# What GitHub says about a step can get lost, so what counts is where main is afterwards. This also looks after a release
# that a person has published before it was in main.
try=0
while where=$(compare) || exit 1; ! in_main "$where"; do
  check_main "$where"
  try=$((try + 1))
  [ "$try" -le 3 ] || stop "The release of $version could not be brought into main. $again" "$(cat "$tmp/said")"
  [ "$try" -eq 1 ] || sleep "$pause"
  authenticated push --force-with-lease="refs/heads/main:$base" "$remote" "$commit:refs/heads/main" \
    > /dev/null 2> "$tmp/said" || cat "$tmp/said" >&2
done
check_main "$where"

hint="main has the version $version, but maybe it is not published yet. $again $by_hand"
for try in 1 2 3; do
  ! has published || break
  [ "$try" -eq 1 ] || sleep "$pause"
  check_tag
  [ "$(ask "$repository/commits/main" --jq .sha)" = "$commit" ] || stop "main has changed. Check the draft by hand."
  gh release edit "$tag" --repo "$GITHUB_REPOSITORY" --draft=false --latest >&2 || true
done
has published || stop "main has the version $version, but it is not published. $again $by_hand"

for try in 1 2 3; do
  [ "$try" -eq 1 ] || sleep "$pause"
  at=$(tagged)
  [ -z "$at" ] || break
done
[ "$at" = "$commit" ] || stop "$tag is published, but its tag is at ${at:-no commit}, and not at $commit."
note "$tag is published, with $(grep -c '^- ' "$dist/notes.md" || true) points in the changelog: https://github.com/$GITHUB_REPOSITORY/releases/tag/$tag"
