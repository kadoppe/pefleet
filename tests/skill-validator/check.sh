#!/usr/bin/env bash
# Advisory only. Install before materializing any skill content.
set -euo pipefail
trap 'echo "Skill Validator unavailable or scan incomplete." >&2; exit 2' ERR
export GIT_NO_LAZY_FETCH=1 GIT_TERMINAL_PROMPT=0
revision=$(git rev-parse HEAD)
echo "Checking bundled skills at $revision"
mkdir -p target/scratch
work=$(mktemp -d "$PWD/target/scratch/validator.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
mkdir "$work/home" "$work/tree"
cp "$(dirname "$0")"/package{,-lock}.json "$work/"
bounded() {
  env -i PATH="$PATH" HOME="$work/home" MISE_AUTO_INSTALL=false MISE_NOT_FOUND_AUTO_INSTALL=false \
    perl -e 'alarm 30; exec @ARGV or die' -- "$@"
}
(cd "$work" && bounded npm ci --ignore-scripts --no-audit --no-fund --no-update-notifier)

skills=claude-plugin/skills
for name in add-goals give-feedback guide learn operate setup; do
  dir=$skills/$name
  git ls-tree -rz "$revision" -- "$dir/" > "$work/list"
  count=0
  while IFS= read -r -d '' entry; do
    [[ $entry == "100644 "* || $entry == "100755 "* ]]
    file=${entry#*$'\t'}
    count=$((count + 1))
    mkdir -p "$work/tree/$(dirname "$file")"
    git cat-file blob "$revision:$file" > "$work/tree/$file"
  done < "$work/list"
  test -f "$work/tree/$dir/SKILL.md"
  printf '%s\t%s\n' "$dir" "$count" >> "$work/expected"
done

cd "$work/tree"
status=0
bounded node "$work/node_modules/@skillland/validator/dist/cli.js" check "$skills" --json > report || status=$?
jq -r 'def present: type == "string" and length > 0;
  .[] | .path as $dir | .report.findings[] |
  if ((.ruleId | present) and (.message | present) and (.fix | present)
      and (.severity | IN("error", "warning", "info", "note"))) then
    "\($dir)/SKILL.md:\(.line // "-") \(.severity) \(.ruleId) \(.message) \(.fix) https://skillland.io/validate/rules/\(.ruleId)"
  else error("Malformed finding for " + $dir) end' report
jq -se --rawfile expected "$work/expected" --argjson status "$status" '
  length == 1 and (.[0] |
    (map([.path, .report.stats.files]) | sort) ==
      ($expected | split("\n") | map(select(length > 0) | split("\t") | [.[0], (.[1]|tonumber)]) | sort)
    and all(.[]; .report | .blocked == [] and .skipped == [] and (.findings | type == "array"))
    and ($status == (if any(.[].report.findings[]; .severity == "error") then 1 else 0 end)))
' report >/dev/null
echo "Checked six skills. See rule links for sources."
exit "$status"
