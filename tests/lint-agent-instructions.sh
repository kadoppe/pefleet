#!/usr/bin/env bash
# Lint the index in both CI and hk. Never stage, stash or install anything.
set -euo pipefail

export MISE_AUTO_INSTALL=false MISE_NOT_FOUND_AUTO_INSTALL=false
# Bound tool lookups and both agnix calls on macOS and Linux.
bounded() {
  perl -e 'alarm 30; exec {$ARGV[0]} @ARGV or die $!' -- "$@"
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
  exit 1
fi

status=0
bounded "$agnix" --format json CLAUDE.md AGENTS.md claude-plugin/skills > report.json || status=$?
jq -r '.diagnostics[] | select(.level != "info") |
  "\(.file):\(.line) \(.rule) \(.message)"' report.json
if ! jq -se --argjson expected "$((skills + 2))" '
  length == 1 and (.[0] | .files_checked == $expected and .summary.errors == 0 and .summary.warnings == 0)
' report.json >/dev/null; then
  echo "Expected $((skills + 2)) files and no errors or warnings. Trim redundant instructions for AS-021." >&2
  exit 1
fi
if (( status != 0 )); then exit "$status"; fi
echo "Checked $((skills)) skill files and both agent rules."
