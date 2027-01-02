#!/usr/bin/env bash
# CI and hk run without arguments, offline.
set -euo pipefail

if [[ $# -gt 1 || ( $# -eq 1 && $1 != --with-skill-validator ) ]]; then
  echo "Usage: $0 [--with-skill-validator]" >&2
  exit 2
fi
export GIT_NO_LAZY_FETCH=1 GIT_TERMINAL_PROMPT=0
export MISE_AUTO_INSTALL=false MISE_NOT_FOUND_AUTO_INSTALL=false
# Bound tool lookups and checks on macOS and Linux.
bounded() {
  perl -e 'alarm 30; exec {$ARGV[0]} @ARGV or die $!' -- "$@"
}

isolated() {
  bounded env -i PATH="$PATH" HOME="$snapshot/home" MISE_AUTO_INSTALL=false MISE_NOT_FOUND_AUTO_INSTALL=false "$@"
}

staged_agnix_version() {
  git cat-file blob :mise.toml > "$snapshot/staged.toml" || return 1
  # Accept one X.Y.Z line before Bash can discard NULs or trailing newlines.
  bounded mise config get --file "$snapshot/staged.toml" 'tools."github:agent-sh/agnix"' |
    perl -0777 -e '
      my $number = qr/0|[1-9][0-9]*/;
      <STDIN> =~ /\A($number\.$number\.$number)\n\z/ or exit 1;
      print $1;
    '
}

mkdir -p target/scratch
snapshot=$(mktemp -d "$PWD/target/scratch/instructions.XXXXXXXX")
trap 'rm -rf "$snapshot"' EXIT

# Keep the pin and instruction blobs together if another process stages edits.
cp "$(git rev-parse --git-path index)" "$snapshot/index"
export GIT_INDEX_FILE="$snapshot/index"

if ! pin=$(staged_agnix_version); then
  echo 'Expected an exact github:agent-sh/agnix version in staged mise.toml. See CONTRIBUTING.md.' >&2
  exit 1
fi

if (( $# )); then
  trap 'echo "Instruction lint unavailable or incomplete." >&2; exit 2' ERR
  # Count staged files independently of CLI discovery and reject unexpected roots.
  git ls-files -sz -- claude-plugin/skills | perl -0ne '
    m{^100(?:644|755) \w+ 0\t(claude-plugin/skills/(?:add-goals|give-feedback|guide|learn|operate|setup))/(.*)\x00$}s
      or die "Unexpected staged skill path or mode\n";
    $count{$1}++;
    $main{$1}++ if $2 eq "SKILL.md";
    END {
      keys(%main) == 6 or die "Expected six staged SKILL.md files\n";
      print "$_\t$count{$_}\n" for sort keys %main;
    }
  ' > "$snapshot/expected"
  # Fetch locked packages before writing the skill files.
  mkdir "$snapshot/home" "$snapshot/tool"
  for manifest in package.json package-lock.json; do
    git cat-file blob ":tests/lint-agent-instructions/$manifest" > "$snapshot/tool/$manifest"
  done
  (cd "$snapshot/tool" && isolated npm ci --ignore-scripts --no-audit --no-fund --no-update-notifier)
fi

# Read blobs directly. Checkout would apply unstaged attributes and filters.
git ls-files -z -- claude-plugin/skills docs README.md CONTRIBUTING.md CLAUDE.md |
  while IFS= read -r -d '' path; do
    mkdir -p "$snapshot/$(dirname "$path")"
    git cat-file blob ":$path" > "$snapshot/$path"
  done
skills=$(git ls-files -z -- 'claude-plugin/skills/*.md' | tr -cd '\0' | wc -c)
if (( skills == 0 )) || [[ $(git ls-files -s -- AGENTS.md) != '120000 '* ||
  $(git rev-parse :AGENTS.md) != "$(printf CLAUDE.md | git hash-object --stdin)" ]]; then
  echo 'Expected staged skills and AGENTS.md pointing to CLAUDE.md.' >&2
  exit 1
fi

ln -s CLAUDE.md "$snapshot/AGENTS.md"

# A parent checkout can ignore target/ entirely. Give discovery its own root.
cd "$snapshot"
unset GIT_DIR GIT_INDEX_FILE GIT_WORK_TREE GIT_COMMON_DIR
git init -q --template=
# Resolve a mise shim once so a config edit cannot switch tools after the probe.
agnix=$(command -v agnix || true)
if [[ $agnix -ef $(command -v mise) ]]; then
  agnix=$(bounded mise which agnix) || agnix=
fi
if [[ -z $agnix ]] || ! bounded "$agnix" --version | cmp -s - <(echo "agnix $pin"); then
  echo "Put agnix $pin on PATH. See CONTRIBUTING.md." >&2
  if (( $# )); then exit 2; fi
  exit 1
fi

status=0
bounded "$agnix" --format json CLAUDE.md AGENTS.md claude-plugin/skills > report.json || status=$?
if (( $# )) && ! jq -se --argjson expected "$((skills + 2))" --argjson status "$status" '
  length == 1 and (.[0] | .files_checked == $expected and (.diagnostics | type == "array")
    and (.summary.errors | type == "number") and (.summary.warnings | type == "number")
    and ($status == 0 or ($status == 1 and (.summary.errors + .summary.warnings > 0))))
' report.json >/dev/null; then
  echo "agnix did not complete the staged check." >&2
  exit 2
fi
jq -r '.diagnostics[] | select(.level != "info") |
  "\(.file):\(.line) \(.rule) \(.message)"' report.json
if ! jq -se --argjson expected "$((skills + 2))" '
  length == 1 and (.[0] | .files_checked == $expected and .summary.errors == 0 and .summary.warnings == 0)
' report.json >/dev/null; then
  echo "Expected $((skills + 2)) files and no errors or warnings. Trim redundant instructions for AS-021." >&2
  status=1
elif (( status == 0 )); then
  echo "Checked $((skills)) skill files and both agent rules."
fi
if (( $# == 0 )); then exit "$status"; fi

agnix_status=$status
status=0
isolated node tool/node_modules/@skillland/validator/dist/cli.js check claude-plugin/skills --json > report || status=$?
jq -se --rawfile expected expected --argjson status "$status" '
  def present: type == "string" and length > 0;
  length == 1 and (.[0] |
    (map([.path, .report.stats.files]) | sort) ==
      ($expected | split("\n") | map(select(length > 0) | split("\t") | [.[0], (.[1]|tonumber)]) | sort)
    and all(.[]; .report | .blocked == [] and .skipped == [] and (.findings | type == "array"))
    and all(.[].report.findings[]; (.ruleId | present) and (.message | present) and (.fix | present)
      and (.severity | IN("error", "warning", "info", "note")) and (.line == null or (.line | type == "number")))
    and ($status == (if any(.[].report.findings[]; .severity == "error") then 1 else 0 end)))
' report >/dev/null
jq -r '.[] | .path as $dir | .report.findings[] |
  "\($dir)/SKILL.md:\(.line // "-") \(.severity) \(.ruleId) \(.message) \(.fix) https://skillland.io/validate/rules/\(.ruleId)"' report
echo "Checked six skills. See rule links for sources."
if (( agnix_status != 0 )); then exit "$agnix_status"; fi
exit "$status"
