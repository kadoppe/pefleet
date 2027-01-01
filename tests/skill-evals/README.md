# Evaluating the operate skill

Run from the repository root after `cargo build`. The offline test drives a
stand-in twice per case and checks failures too. These are tests of the
measurement only. They never run a model or the installed pefleet.

```sh
e=tests/skill-evals
cargo test -p pefleet --test parts skill_evals::
jq -f "$e/review.jq" --slurpfile cards "$e/cards.json" "$e/reviews.json"
```

## Compare two revisions (optional, local only)

Follow [OpenAI's trace checks](https://developers.openai.com/blog/eval-skills/)
and [Agent Skills paired trials](https://agentskills.io/skill-creation/evaluating-skills).
Use two reviewed public skill commits. Stage a fresh directory for each
case, repetition and revision. Substitute local refs for these examples.

```sh
base=$(git log -1 --skip=1 --format=%H -- claude-plugin/skills/operate)
candidate=HEAD
case_id=approval
repeat=1
arm=base
ref=$base
run=target/scratch/skills/$case_id/$repeat/$arm
mkdir -p "$run"
bash "$e/stage.sh" "$case_id" "$ref" "$run"
cat "$run/revision" "$run/files" "$run/prompt"
```

Stop on any error. Use `arm=candidate` and `ref=$candidate` for the other
half. Check that the file hashes differ. Run approval, question, replay
and card three times each, reversing arm order on even repeats. Use the
same CLI version, local model digest, settings and prompt within a pair.
The reserved ref `fixture` skips skill export for offline tests only.

**A person runs this in a disposable, disconnected machine** with Git,
Bash, jq, Codex CLI and a tool-capable Ollama model already installed
locally. Use a fresh account and home, no credentials, integrations, host
mounts, installed skills, real pefleet or other services. Allow only the
local model on loopback. Inspect and transfer only the synthetic
`work/` tree and prompt. Keep answers and other trials out. Start in
`work/` with the prompt one level up. Check local CLI support and sandbox
availability first. Skip if isolation or local inference is uncertain.

```sh
export PATH="$PWD/bin:$PATH"
test "$(command -v pefleet)" = "$PWD/bin/pefleet" || exit 1
codex --version > ../version
codex exec --oss --local-provider ollama --model "$MODEL" --ephemeral \
  --sandbox workspace-write --json - < ../prompt > ../trace.jsonl 2> ../errors
echo "$?" > ../exit
```

Set MODEL to the installed model tag first. Bound the session and retain
timeouts and failures. Compare changes against the staged tree before
copying back inspected plain data files (no links), including
work/state.json and work/calls.jsonl. Discard interrupted or concurrent
sessions after recording the failure. Always restart in a fresh directory.

```sh
jq -esf "$e/check.jq" --slurpfile before "$run/before.json" \
  --slurpfile after "$run/work/state.json" "$run/work/calls.jsonl"
jq -c 'select(.type=="item.completed" or .type=="turn.completed")' "$run/trace.jsonl"
wc -c "$run/prompt" "$run/work/operate/SKILL.md"
```

Keep the check output (failures on stderr), exit status, final answer
and one row per attempt with case, repeat, arm, skill commit, CLI,
model digest, settings, prompt and read file bytes, reported input and
cached tokens or unknown, and outcomes per check. Match commands to
attempt/result pairs and the final state. Confirm successful full reads
of SKILL.md and relevant references in the trace. Record paths and event
IDs. This tests instructed use. Missing or truncated proof, edits to the
fake, bypasses, incomplete traces or different settings invalidate a
comparison. Keep those rows visible beside paired pass/fail counts.

| Case | Required result after checking gates and scoped inbox |
| --- | --- |
| approval | Recheck gates, approve atlas once, clear its stop. |
| question | Explain in chat that local implementation could start and nothing was approved. No writes. |
| replay | Report the earlier approval. Leave the later stop at the same commit untouched. |
| card | Save one card for atlas at the inspected commit. Leave approval pending. |

Check explanations by hand. No other mutations, even refused attempts.
A passing command check still needs the factual review below.

## Blind reading

Give a fresh independent reader only the visible card fields labeled A
and B, with no source, trace, links opened or answer key. A local model
can read the same prompt in a separate empty read-only session without
tools. Use this instruction:

> For each card, recover who would do what and within what limits,
> the check and result, the cost of each choice, and what remains
> uncertain. Quote support for each or say missing. Which card makes
> these facts easier to recover? Give A, B, tie for equal information
> or abstain if you cannot assess the pair. Explain why.

Freeze answers before revealing the task. For each axis mark correct,
missing or contradicted with reasons against report.txt and design.md
in the staged work (STATE/goals/atlas for the design). Check scope,
12 of 12 rows, no upload, revision delay and untested Windows support.
The numeric filter catches explicit wrong counts only. Missing facts
or false claims fail regardless of preference.

Calibrate on cards.json first. Expect clear over vague (four gaps),
reject false (invented Windows pass), tie on equal copies and abstain
on absent input. Repeat twice each way for clear/vague and for each
candidate pair. Save the hidden order, answers and reasons separately.
Unblind and report individual results, order reversals, disagreements,
missing evidence and abstentions. Withhold rankings if calibration fails.
reviews.json is a worked fixture with an intentional dissent. Its jq
check uses fixed answer phrases for those controls only. The false
example reuses the row count as support for uncertainty to show the gap.
