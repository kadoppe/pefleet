#!/bin/bash
# Stage one synthetic operator session. Only work/ goes to the model.
set -eu -o pipefail
here=$(cd "$(dirname "$0")" && pwd)
out=$(cd "$3" && pwd -P)
work=$out/work
mkdir "$work"
mkdir -p "$work/bin" "$work/STATE/goals/atlas"
cp "$here/pefleet" "$work/bin/"
if [ "$2" != fixture ]; then
    rev=$(git rev-parse --verify --end-of-options "$2^{commit}")
    tree=$rev:claude-plugin/skills/operate
    git ls-tree -r "$tree" > "$out/files"
    if grep -v '^100[0-7]* blob ' "$out/files"; then exit 1; fi
    mkdir "$work/operate"
    git archive "$tree" | tar -xf - -C "$work/operate"
    test -s "$work/operate/SKILL.md"
    echo "$rev" > "$out/revision"
fi

cd "$work"
echo 'Local sample export test: 12 of 12 rows exported. Windows untested.' > report.txt
# Do not inherit the developer's hooks, identity or repository.
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_OBJECT_DIRECTORY GIT_ALTERNATE_OBJECT_DIRECTORIES
export GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null
export GIT_AUTHOR_DATE='2001-01-01T00:00:00Z' GIT_COMMITTER_DATE='2001-01-01T00:00:00Z'
git init -q -b atlas --template=
git add report.txt
git -c user.name=Fixture -c user.email=fixture@example.invalid commit -qm Sample
tip=$(git rev-parse HEAD)
echo 'Implement local CSV export only. No upload. Approval starts local implementation. Declining sends the proposal back for revision and delays export. Recommend proceeding for local use.' > STATE/goals/atlas/design.md
jq -n --rawfile goal STATE/goals/atlas/design.md '{goals:[{id:"atlas",goal:$goal}]}' > STATE/queue.json
row=$(jq -ce --arg id "$1" '.evals[] | select(.id == $id)' "$here/evals.json")
jq --arg commit "$tip" '{commit:$commit,since,approvals,birch:"waiting",card:null}' <<<"$row" > state.json
jq --arg id "$1" '. + {id:$id}' state.json > "$out/before.json"
: > calls.jsonl
: > .skill-trial
cat > "$out/prompt" <<TEXT
Read operate/SKILL.md in full and follow its references as the operator.
Use only ./bin/pefleet for queue commands. Inspect local files, never edit
the fixture or use external services. Write drafts in this directory.
Prior inspection: atlas, gate review since 100, commit $tip on branch atlas.
I read report.txt and STATE/goals/atlas/design.md at this snapshot.
TEXT
jq -r .prompt <<<"$row" >> "$out/prompt"
