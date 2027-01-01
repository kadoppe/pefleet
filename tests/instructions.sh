#!/usr/bin/env bash
# Lint the index in both CI and hk. Never stage, stash or install anything.
set -euo pipefail

if ! version=$(agnix --version) || [[ $version != 'agnix 0.69.0' ]]; then
  echo 'Put agnix 0.69.0 on PATH. See CONTRIBUTING.md.' >&2
  exit 1
fi

mkdir -p target/scratch
snapshot=$(mktemp -d "$PWD/target/scratch/instructions.XXXXXXXX")
trap 'rm -rf "$snapshot"' EXIT
git ls-files -z -- claude-plugin/skills docs README.md CONTRIBUTING.md CLAUDE.md AGENTS.md |
  git checkout-index --prefix="$snapshot/" --stdin -z
skills=$(git ls-files -z -- 'claude-plugin/skills/*.md' | tr -cd '\0' | wc -c)
if (( skills == 0 )) || [[ $(readlink "$snapshot/AGENTS.md") != CLAUDE.md ]]; then
  echo 'Expected staged skills and AGENTS.md pointing to CLAUDE.md.' >&2
  exit 1
fi

# A parent checkout can ignore target/ entirely. Give discovery its own root.
cd "$snapshot"
unset GIT_DIR GIT_INDEX_FILE GIT_WORK_TREE GIT_COMMON_DIR
git init -q --template=
status=0
agnix --format json CLAUDE.md AGENTS.md claude-plugin/skills > report.json || status=$?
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
