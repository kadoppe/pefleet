#!/usr/bin/env bash
# Publish a version that was built and tested: make the draft, bring the commit into main, and publish the draft, which
# makes the tag. Nothing reaches main before the files are with GitHub. Each step looks first whether it was done, so
# after a failure, run the same again.
# If main has moved on, GitHub merges the commit. If that has a conflict, the draft goes away and main stays as it is.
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
again="Open this run and click on \"Re-run failed jobs\"."
hint="$again"

tmp=$(mktemp -d)
trap 'rm -r "${tmp:?}"' EXIT

# The releases for this tag, each as its ID and "draft" or "published". There can be several drafts.
releases() {
  ask "$repository/releases?per_page=100" \
    --jq ".[] | select(.tag_name == \"$tag\") | \"\(.id) \(if .draft then \"draft\" else \"published\" end)\""
}
published() { local all; all=$(releases) || exit 1; [[ "$all" = *published* ]]; }
delete_drafts() {
  local all id what
  all=$(releases)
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

# GitHub would publish the draft for a tag that is there, wherever that is
at=$(tagged)
[ -z "$at" ] || [ "$at" = "$commit" ] || stop "The tag $tag is at $at already, and not at $commit. Nothing was done."

if ! published; then
  delete_drafts
  gh release create "$tag" --repo "$GITHUB_REPOSITORY" --draft --target "$commit" --title "$tag" \
    --notes-file "$dist/notes.md" "$dist"/*.tar.gz "$dist"/*.deb "$dist/SHA256SUMS" >&2 \
    || stop "The draft of $tag could not be made. $again"

  # What GitHub says about a step can get lost, so what counts is where main is afterwards.
  landed="" conflict="" try=0
  while :; do
    where=$(ask "$repository/compare/$commit...main" --jq .status)
    case "$where" in identical | ahead) landed=1; break ;; esac
    try=$((try + 1))
    [ "$try" -le 3 ] || break
    [ "$try" -eq 1 ] || sleep "$pause"
    conflict=""
    if [ "$where" = behind ]; then
      gh api "$repository/git/refs/heads/main" --method PATCH -f "sha=$commit" -F force=false > /dev/null 2> "$tmp/said" || true
    else
      gh api "$repository/merges" --method POST -f base=main -f "head=$commit" -f "commit_message=Merge the release of $version" \
        > /dev/null 2> "$tmp/said" || ! grep -q '(HTTP 409)' "$tmp/said" || conflict=1
    fi
    cat "$tmp/said" >&2
  done
  if [ -n "$conflict" ]; then
    delete_drafts
    stop "What has come to main meanwhile has a conflict with the release of $version. main is as it was, and the next try begins from what it has now."
  fi
  [ -n "$landed" ] || stop "The release of $version could not be brought into main. $again" "$(cat "$tmp/said")"

  hint="main has the version $version, but maybe it is not published yet. $again"
  for try in 1 2 3; do
    [ "$try" -eq 1 ] || sleep "$pause"
    gh release edit "$tag" --repo "$GITHUB_REPOSITORY" --draft=false --latest >&2 || true
    ! published || break
  done
  published || stop "main has the version $version, but it is not published. $again"
fi

for try in 1 2 3; do
  [ "$try" -eq 1 ] || sleep "$pause"
  at=$(tagged)
  [ -z "$at" ] || break
done
[ "$at" = "$commit" ] || stop "$tag is published, but its tag is at ${at:-no commit}, and not at $commit."
note "$tag is published, with $(grep -c '^- ' "$dist/notes.md" || true) points in the changelog: https://github.com/$GITHUB_REPOSITORY/releases/tag/$tag"
