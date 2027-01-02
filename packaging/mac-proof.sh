#!/usr/bin/env bash
# probe prints the evidence to put on a successful candidate test.
# rehearse and land require that very evidence again, or a full test.
set -euo pipefail
cd "$(dirname "$0")/.."
. packaging/github.sh
mode=$1 value=$2
: "${BASE:?expected the base of the release}"
[[ "$BASE" =~ ^[0-9a-f]{40}$ && "$COMMIT" =~ ^[0-9a-f]{40}$ ]]
[[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
[[ "$GITHUB_RUN_ID" =~ ^[1-9][0-9]*$ && "$GITHUB_RUN_ATTEMPT" =~ ^[1-9][0-9]*$ ]]
case "$mode" in
  probe)
    [ "$GITHUB_RUN_ATTEMPT" = 1 ]
    fingerprint=$value
    run=$(latest_ci "$BASE")
    ;;
  rehearse|land)
    # Re-running only failed jobs retains completed full tests of this commit.
    if [[ "$value" == "$GITHUB_RUN_ID:"*":$BASE:$COMMIT:$VERSION:full" ]]; then
      rest=${value#*:}
      attempt=${rest%%:*}
      [[ "$attempt" =~ ^[1-9][0-9]*$ && "$attempt" -le "$GITHUB_RUN_ATTEMPT" ]]
      [ "$value" = "$GITHUB_RUN_ID:$attempt:$BASE:$COMMIT:$VERSION:full" ]
      packaging/wait-for-ci.sh "$BASE" "$CI_RUN" "$CI_ATTEMPT"
      exit 0
    fi
    run=$CI_RUN
    [ "$CI_ATTEMPT" = 1 ]
    # A repeated Mac job always runs in full. If another job alone was
    # repeated, verify GitHub retained the first attempt's successful test.
    prefix="$GITHUB_RUN_ID:1:$BASE:$COMMIT:$VERSION"
    if [ "$GITHUB_RUN_ATTEMPT" != 1 ]; then
      gh api "$repository/actions/runs/$GITHUB_RUN_ID/jobs?filter=latest&per_page=100" |
        jq -se --argjson run "$GITHUB_RUN_ID" --arg sha "$GITHUB_SHA" --argjson attempt "$GITHUB_RUN_ATTEMPT" '
          def passed($name):
            [.jobs[] | select(.name == $name)] |
            length == 1 and (.[0] | .run_id == $run and .head_sha == $sha and
              (.run_attempt | type == "number" and . >= 1 and . <= $attempt and floor == .) and
              .status == "completed" and .conclusion == "success");
          length == 1 and (.[0] |
            (.jobs|type) == "array" and .total_count == (.jobs|length) and
            passed("Build / Mac core") and passed("Build / Mac verification") and
            ([.jobs[] | select(.name == "Build / Test (aarch64-apple-darwin)")] |
             length == 1 and (.[0] | .run_id == $run and .head_sha == $sha and
               .run_attempt == 1 and .status == "completed" and .conclusion == "success" and
               ([.steps[] | select(.name == "Check the extension version")] |
                length == 1 and .[0].status == "completed" and .[0].conclusion == "success"))))' >/dev/null
    fi
    fingerprint=${value##*:}
    ;;
  *) exit 2 ;;
esac
[[ "$run" =~ ^[1-9][0-9]*$ ]]
[[ "$EXPECTED_TREE" =~ ^[0-9a-f]{40}$ && "$fingerprint" =~ ^[0-9a-f]{64}$ ]]
# Only the Rust job uploads this name. Do not download any bytes from CI.
artifact=$(gh api "$repository/actions/runs/$run/artifacts?per_page=100" |
  jq -ser --argjson repo "$GITHUB_REPOSITORY_ID" --argjson run "$run" --arg base "$BASE" \
    --arg name "mac-v2-$BASE-$run-1-$fingerprint" '
    select(length == 1) | .[0] |
    select((.artifacts|type) == "array" and .total_count == (.artifacts|length)) |
    [.artifacts[] | select(.name == $name)] | select(length == 1) | .[0] |
    select(.expired == false and .workflow_run.id == $run and .workflow_run.head_sha == $base and
      .workflow_run.repository_id == $repo and .workflow_run.head_repository_id == $repo) |
    .id | select(type == "number" and . > 0 and floor == .)')
jobs=$(verified_ci_jobs "$BASE" "$run" 1)
job=$(jq -er '
  def checked($name; $steps):
    .jobs[] | select(.name == $name) |
    [.steps[] | select(.name as $n | $steps | index($n))] as $found |
    select([$found[].name] == $steps and
      all($found[]; .status == "completed" and .conclusion == "success")) | .id;
  select(all(.jobs[]; .run_attempt == 1)) |
  [checked("Rust (macos-latest)"; ["Test the workspace core","Record Mac inputs"]),
   checked("Mac debug outside"; ["Test the outside complement"]),
   checked("Mac inventory"; ["Compare test lists"])] |
  select(length == 3) | join(":")' <<< "$jobs")
head=$(gh api "$repository/commits/main" --jq .sha)
[ "$head" = "$BASE" ] || { [ "$mode" = land ] && [ "$head" = "$COMMIT" ]; } || exit 1
proof="$EXPECTED_TREE:$run:1:$job:$artifact:$fingerprint"
if [ "$mode" = probe ]; then
  echo "$proof"
else
  [ "$value" = "$prefix:$proof" ] || stop "The Mac test evidence has changed. Start again with full tests."
fi
