#!/usr/bin/env bash
# CI and hk run the required linters without arguments, offline.
set -euo pipefail
linters=(agnix:required skill-validator:advisory)
run_linter() {
  case $1 in
    agnix) lint_agnix ;;
    skill-validator) lint_skill_validator ;;
    *) exit 2 ;;
  esac
}

export GIT_NO_LAZY_FETCH=1 GIT_TERMINAL_PROMPT=0
export MISE_OFFLINE=true MISE_AUTO_INSTALL=false MISE_NOT_FOUND_AUTO_INSTALL=false
# Bound tool lookups and checks on macOS and Linux.
bounded() {
  perl -e 'alarm 30; exec {$ARGV[0]} @ARGV or die $!' -- "$@"
}

# Read the same frozen index into each tool's own tree without checkout filters.
materialize() {
  git ls-files -z -- "$@" |
    while IFS= read -r -d '' path; do
      mkdir -p "$tree/$(dirname "$path")"
      git cat-file blob ":$path" > "$tree/$path"
    done
}

staged_version() {
  git cat-file blob ":$1" > "$snapshot/staged.toml" || return 1
  # Accept one X.Y.Z line before Bash can discard NULs or trailing newlines.
  bounded mise config get --file "$snapshot/staged.toml" "$2" |
    perl -0777 -e '
      my $number = qr/0|[1-9][0-9]*/;
      <STDIN> =~ /\A($number\.$number\.$number)\n\z/ or exit 1;
      print $1;
    '
}

lint_agnix() {
  echo "agnix checks skill Markdown, CLAUDE.md and AGENTS.md."
  if ! pin=$(staged_version mise.toml 'tools."github:agent-sh/agnix"'); then
    echo 'Expected an exact github:agent-sh/agnix version in staged mise.toml. See CONTRIBUTING.md.' >&2
    exit 2
  fi
  materialize claude-plugin/skills docs README.md CONTRIBUTING.md CLAUDE.md
  skills=$(git ls-files -z -- 'claude-plugin/skills/*.md' | tr -cd '\0' | wc -c)
  if (( skills == 0 )) || [[ $(git ls-files -s -- AGENTS.md) != '120000 '* ||
    $(git rev-parse :AGENTS.md) != "$(printf CLAUDE.md | git hash-object --stdin)" ]]; then
    echo 'Expected staged skills and AGENTS.md pointing to CLAUDE.md.' >&2
    exit 2
  fi

  ln -s CLAUDE.md "$tree/AGENTS.md"

  # A parent checkout can ignore target/ entirely. Give discovery its own root.
  cd "$tree"
  unset GIT_DIR GIT_INDEX_FILE GIT_WORK_TREE GIT_COMMON_DIR
  git init -q --template=
  # Resolve a mise shim once so a config edit cannot switch tools after the probe.
  agnix=$(command -v agnix || true)
  if [[ $agnix -ef $(command -v mise) ]]; then
    agnix=$(bounded mise which agnix) || agnix=
  fi
  if [[ -z $agnix ]] || ! bounded "$agnix" --version | cmp -s - <(echo "agnix $pin"); then
    echo "Put agnix $pin on PATH. See CONTRIBUTING.md." >&2
    exit 2
  fi
  status=0
  bounded "$agnix" --format json CLAUDE.md AGENTS.md claude-plugin/skills > report.json || status=$?
  if ! jq -se --argjson expected "$((skills + 2))" --argjson status "$status" '
    length == 1 and (.[0] | .files_checked == $expected and (.diagnostics | type == "array")
      and all(.diagnostics[]; .level | IN("error", "warning", "info"))
      and .summary.errors == ([.diagnostics[] | select(.level == "error")] | length)
      and .summary.warnings == ([.diagnostics[] | select(.level == "warning")] | length)
      and ($status == 0 or ($status == 1 and (.summary.errors + .summary.warnings > 0))))
  ' report.json >/dev/null; then
    echo "agnix did not complete the staged check." >&2
    exit 2
  fi
  jq -r '.diagnostics[] | select(.level != "info") |
    "\(.file):\(.line) \(.rule) \(.message)"' report.json
  if ! jq -e '.summary.errors == 0 and .summary.warnings == 0' report.json >/dev/null; then
    echo "Expected no errors or warnings. Trim redundant instructions for AS-021." >&2
    exit 10
  fi
  echo "Checked $((skills)) skill files and both agent rules."
}

validator_tools() {
  node_pin=$(staged_version mise.skills.toml tools.node)
  pin=$(staged_version mise.skills.toml 'tools."npm:@skillland/validator"')
  # Load only exact tool requests from the index, never staged tasks or hooks.
  printf '[tools]\nnode = "%s"\n"npm:@skillland/validator" = "%s"\n' "$node_pin" "$pin" > "$tree/mise.skills.toml"
  deps=".mise/locks/mise.skills/npm-skillland-validator/$pin"
  materialize mise.skills.lock "$deps/package.json" "$deps/aube-lock.yaml"
  test -s "$tree/mise.skills.lock"
  test -s "$tree/$deps/package.json"
  node=$(cd "$tree" && bounded mise -E skills --locked where node)/bin/node || return 2
  package=$(cd "$tree" && bounded mise -E skills --locked where npm:@skillland/validator)/node_modules/@skillland/validator || return 2
  mkdir "$snapshot/home"
  bounded env -i HOME="$snapshot/home" "$node" --version | cmp -s - <(echo "v$node_pin")
  jq -e --arg pin "$pin" '.name == "@skillland/validator" and .version == $pin' "$package/package.json" >/dev/null
  # mise's Aube layout puts yaml beside the real (symlinked) package.
  yaml=$(jq -er 'select(.name == "yaml") | .version' "$package/../../yaml/package.json")
  grep -Fxq "  yaml@$yaml:" "$tree/$deps/aube-lock.yaml"
}

lint_skill_validator() {
  echo "skill-validator checks six bundled skills. CLAUDE.md and AGENTS.md unsupported."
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
  trap 'echo "Check staged pins and run mise -E skills install --locked node npm:@skillland/validator." >&2; exit 2' ERR
  validator_tools
  trap 'exit 2' ERR
  materialize claude-plugin/skills
  cd "$tree"
  status=0
  bounded env -i HOME="$snapshot/home" "$node" "$package/dist/cli.js" check claude-plugin/skills --json > report || status=$?
  jq -se --rawfile expected "$snapshot/expected" --argjson status "$status" '
    def present: type == "string" and length > 0;
    length == 1 and (.[0] | type == "array" and
      (map([.path, .report.stats.files]) | sort) ==
        ($expected | split("\n") | map(select(length > 0) | split("\t") | [.[0], (.[1]|tonumber)]) | sort)
      and all(.[]; .report | .blocked == [] and .skipped == [] and (.findings | type == "array"))
      and all(.[].report.findings[]; (.ruleId | present) and (.message | present) and (.fix | present)
        and (.severity | IN("error", "warning", "info", "note")) and (.line == null or (.line | type == "number")))
      and ($status == (if any(.[].report.findings[]; .severity == "error") then 1 else 0 end)))
  ' report >/dev/null
  jq -r '.[] | .path as $dir | .report.findings[] |
    "\($dir)/SKILL.md:\(.line // "-") \(.severity) \(.ruleId) \(.message) \(.fix) https://skillland.io/validate/rules/\(.ruleId)"' report
  findings=$(jq '[.[].report.findings[]] | length' report)
  if (( findings )); then
    exit 10
  fi
}

# Resolve every name before starting any tool. Only registered functions can run.
selected=()
if (( $# == 0 )) || [[ $# == 1 && $1 == all ]]; then
  for entry in "${linters[@]}"; do
    if (( $# )) || [[ $entry == *:required ]]; then selected+=("$entry"); fi
  done
else
  for name in "$@"; do
    for entry in "${linters[@]}"; do
      if [[ $name == "${entry%:*}" ]]; then
        if [[ " ${selected[*]-} " == *" $entry "* ]]; then continue 2; fi
        selected+=("$entry")
        continue 2
      fi
    done
    echo "Unknown linter: $name. Choose all or names from: ${linters[*]}" >&2
    exit 2
  done
fi

trap 'echo "Could not prepare the staged snapshot." >&2; exit 2' ERR
mkdir -p target/scratch
snapshot=$(mktemp -d "$PWD/target/scratch/instructions.XXXXXXXX")
trap 'rm -rf "$snapshot"' EXIT

# Keep the pin and instruction blobs together if another process stages edits.
cp "$(git rev-parse --git-path index)" "$snapshot/index"
export GIT_INDEX_FILE="$snapshot/index"
trap - ERR

# Keep errexit inside each adapter even when collecting failures in the parent.
result=0
set +e
for entry in "${selected[@]}"; do
  name=${entry%:*}
  policy=${entry#*:}
  (
    set -eE
    trap 'exit 2' ERR
    tree=$(mktemp -d "$snapshot/tree.XXXXXXXX")
    run_linter "$name"
  )
  case $? in
    0) outcome=passed ;;
    10)
      outcome=findings
      if [[ $policy == required && $result == 0 ]]; then result=1; fi
      ;;
    *) outcome="incomplete or unavailable"; result=2 ;;
  esac
  echo "$name ($policy): $outcome"
done
exit "$result"
