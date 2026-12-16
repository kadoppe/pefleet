#!/usr/bin/env bash
# Make one commit on a branch of GitHub out of all that differs in the working tree from a commit, also new files.
# GitHub makes it and signs it, so this needs no key. The branch has to be at that commit. Nothing changes here.
# Prints the new commit, but only if it has exactly the files that are here.
# Usage: GITHUB_REPOSITORY=owner/name packaging/commit.sh <branch> <commit> <subject> [text]
set -euo pipefail

[ $# -ge 3 ] && [ $# -le 4 ] && [[ "$2" =~ ^[0-9a-f]{40}$ ]] && [ -n "$3" ] \
  || { echo "usage: packaging/commit.sh <branch> <commit, all 40 digits> <subject> [text]" >&2; exit 2; }
branch="$1" base="$2" subject="$3" text="${4:-}"
cd "$(dirname "$0")/.."
. packaging/github.sh

tmp=$(mktemp -d)
trap 'rm -r "${tmp:?}"' EXIT

# An index of its own. What is sent and the tree to expect both come from it.
export GIT_INDEX_FILE="$tmp/index"
git read-tree "$base"
git add --all
tree=$(git write-tree)
git diff-index --cached --no-renames --name-status -z "$base" > "$tmp/changes"
[ -s "$tmp/changes" ] || stop "Nothing differs from $base, so there is nothing to commit."

# A file can be longer than an argument may be, so each goes through a pipe. Base64 keeps every byte of it.
: > "$tmp/additions"; : > "$tmp/deletions"
while IFS= read -r -d '' how && IFS= read -r -d '' file; do
  if [ "$how" = D ]; then
    jq -n --arg path "$file" '{$path}' >> "$tmp/deletions"
  else
    git cat-file blob ":0:$file" | base64 | tr -d '\n' | jq -R -s --arg path "$file" '{$path, contents: .}' >> "$tmp/additions"
  fi
done < "$tmp/changes"

# GitHub refuses if the branch is not at $base any more
jq -n --arg repository "$GITHUB_REPOSITORY" --arg branch "$branch" --arg base "$base" --arg subject "$subject" --arg text "$text" \
  --slurpfile additions "$tmp/additions" --slurpfile deletions "$tmp/deletions" '{
    query: "mutation($input: CreateCommitOnBranchInput!) { createCommitOnBranch(input: $input) { commit { oid tree { oid } signature { isValid } } } }",
    variables: {input: {
      branch: {repositoryNameWithOwner: $repository, branchName: $branch},
      expectedHeadOid: $base,
      message: {headline: $subject, body: $text},
      fileChanges: {$additions, $deletions}
    }}
  }' > "$tmp/request"
answer=$(ask graphql --input - < "$tmp/request")
made=$(jq -r '.data.createCommitOnBranch.commit | "\(.oid) \(.tree.oid) \(.signature.isValid // false)"' <<< "$answer")
read -r commit its_tree signed <<< "$made"
[[ "$commit" =~ ^[0-9a-f]{40}$ ]] || stop "GitHub has not said which commit it made." "$answer"
# For example, it cannot set the mode of a file
[ "$its_tree" = "$tree" ] || stop "The commit $commit on GitHub does not have the files that are here. Its tree is $its_tree, and not $tree."

[ "$signed" = true ] && signed="has signed it" || signed="has not signed it"
note "\"$subject\" is $commit, and GitHub $signed"
echo "$commit"
