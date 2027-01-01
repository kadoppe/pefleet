#!/usr/bin/env bash
# Lint the index in both CI and hk. Never stage, stash or install anything.
set -euo pipefail

export MISE_AUTO_INSTALL=false MISE_NOT_FOUND_AUTO_INSTALL=false
mkdir -p target/scratch
snapshot=$(mktemp -d "$PWD/target/scratch/instructions.XXXXXXXX")
trap 'rm -rf "$snapshot"' EXIT
git cat-file blob :mise.toml > "$snapshot/staged.toml"
if ! pin=$(mise config get --file "$snapshot/staged.toml" 'tools."github:agent-sh/agnix"') ||
  [[ ! $pin =~ ^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ]]; then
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
# A mise shim selects the tool by directory. Probe it where we lint.
# Bound both calls on macOS and Linux, including the version probe.
lint() {
  perl -e 'alarm 30; exec "agnix", @ARGV or die $!' -- "$@"
}

if ! version=$(lint --version) || [[ $version != "agnix $pin" ]]; then
  echo "Put agnix $pin on PATH. See CONTRIBUTING.md." >&2
  exit 1
fi

status=0
lint --format json CLAUDE.md AGENTS.md claude-plugin/skills > report.json || status=$?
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
