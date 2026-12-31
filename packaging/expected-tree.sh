#!/usr/bin/env bash
# Predict the tree from the clean base, independently of cargo update,
# real-run rows and the checkout used to prepare the release.
set -euo pipefail
export LC_ALL=C
base=$1 version=$2
[[ "$base" =~ ^[0-9a-f]{40}$ && "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
[[ "$RELEASE_DATE" =~ ^[0-9]{4}-[0-9]{2}-[0-9]{2}$ ]]
tmp=$(mktemp -d)
trap 'rm -r "${tmp:?}"' EXIT
export GIT_INDEX_FILE="$tmp/index"
git read-tree "$base"
git ls-files --stage -- Cargo.toml Cargo.lock CHANGELOG.md changelog.d |
  awk '$1 != "100644" {exit 1}'
git ls-files -z -- Cargo.toml Cargo.lock CHANGELOG.md changelog.d packaging/collect.sh |
  git checkout-index --prefix="$tmp/" -z --stdin
bash "$tmp/packaging/collect.sh" "$version" >&2
git ls-files -z -- changelog.d | git update-index --force-remove -z --stdin

old=$(awk '/^\[/ {p = $0 == "[workspace.package]"} p && /^version = / {print $3}' "$tmp/Cargo.toml")
[[ "$old" =~ ^\"[0-9]+\.[0-9]+\.[0-9]+\"$ ]]
jq -en --argjson old "$old" --arg new "$version" '
  def parts: split(".") | map(tonumber);
  ($old|parts) < ($new|parts)' >/dev/null
# Only four version lines may change. Preserve all other bytes and modes.
for file in Cargo.toml Cargo.lock; do
  awk -v old="$old" -v new="\"$version\"" -v manifest="$file" '
    /^\[/ { replace = manifest == "Cargo.toml" && $0 == "[workspace.package]" }
    manifest == "Cargo.lock" && /^name = "pefleet(-extensions|-kernel)?"$/ {
      if (seen[$0]++) exit 1
      replace = 1
    }
    replace && /^version = / {
      if ($0 != "version = " old) exit 1
      $0 = "version = " new
      count++
      replace = 0
    }
    { print }
    END { if (count != (manifest == "Cargo.toml" ? 1 : 3)) exit 1 }
  ' "$tmp/$file" > "$tmp/new"
  mv "$tmp/new" "$tmp/$file"
done
for file in Cargo.toml Cargo.lock CHANGELOG.md; do
  blob=$(git hash-object -w "$tmp/$file")
  git update-index --cacheinfo "100644,$blob,$file"
done
git write-tree
