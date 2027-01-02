# Evaluating model workflows

Run at the root with Python 3.10+, jq and the usual build prerequisites.
Only the optional pilot needs Promptfoo. Nothing here starts an agent.
Keep logs under `target/scratch` and leave TMPDIR alone.

```sh
mkdir -p target/scratch
export CARGO_TARGET_DIR="$PWD/target/scratch/build"
cargo build --offline >target/scratch/build.log 2>&1
cargo test --offline -p pefleet --test parts --test outside -- \
  skill_evals:: workflow_ sent:: orchestrate:: delivery:: agents:: \
  texts::what_a_worker_is_sent planned_summary_keeps_unicode \
  planned_next_dashboard_reaches_one_worker the_worker_answers_and_the_goal_stays \
  the_worker_writes_the_card_that_is_missing a_park_card_errand_does_not_complete_the_step \
  idle_inbox_reply_reaches_the_same_chat_once_and_rearms receipt_ends_a_blocked_replay \
  answer_timing_of_a_correction --nocapture >target/scratch/workflows.log 2>&1
grep '^{"path"' target/scratch/workflows.log | jq -c '[.path,.source,.criteria,.model,.gap]'
```

Stop on failure. The JSON lines test the **measurement** with known fixture
answers. Every row names a permitted choice, a forbidden one, evidence,
criteria, input bytes and hash. Only the Rust tests observe effects.
The model did not run. Free-form meaning still needs review.
An `instruction_check` failure records a known conflict separately. For
`written/current`, the operator must check a successful take, current
scope and later corrections, then act once without asking again. A batch
receipt, a question and a replay grant no such permission. The test suite
can validate its controls while reporting a conflicting shipped instruction.

| Inputs | What to inspect |
|---|---|
| [Cases](cases.txt) and [expansion](workflows.py) | Skill selection, explicit use, worker exclusion, references, briefings, monitoring, intake, card and recovery decisions. |
| [Worker snapshots](../../crates/pefleet/tests/texts/requests.txt) | `texts::what_a_worker_is_sent` compares the actual parts and assembled messages. Extension findings and redeclarations are synthetic substitutions. |
| [Outside tests](../../crates/pefleet/tests/outside/sent.rs) | Every shipped pipeline preview, rules delivered to a stand-in, both guidance roles and one update notification. Other tests cover actual argv, delivery failure, Planned intake, questions, cards and replay. |
| [Operator trials](../../crates/pefleet/tests/parts/skill_evals.rs) | Check attempts and results, ordering, authority and final state twice with fresh stand-ins. [Written answers](../../crates/pefleet/tests/outside/inbox/answers.rs) separate saving text from applying one verified reply. |

Add one row per distinct decision. Use a unique path, a short source
excerpt, a synthetic observation and two different actions. Update the
source mapping and [failure controls](controls.py). Discovery checks skills,
references, prompts, request variants, dispatch arms, send sites and fix
producers. Review new transports and indirect calls by hand. A matching
excerpt alone says nothing about whether a model follows it.

## Turn feedback into a regression case

Count distinct decisions in the existing feedback review. For a recurring
mistake, compare the condition and consequences with [cases.txt](cases.txt)
and the cases expanded by [workflows.py](workflows.py). Reuse a matching
decision even if the wording differs. If the suite is unavailable, report
coverage as unknown. Do not collect more data to make a case.

For ordinary written replies, select one classification below. From the
repository root, pass only these labels. Never paste a record, quote or
identifier. The offline helper accepts one JSON object up to 1024 bytes,
rejects unknown input without echoing it and writes only to stdout on success.

```sh
echo '{"workflow":"ordinary-written","condition":"current-yes","failure":"ask-again"}' | python3 -IB tests/skill-evals/feedback.py
```

| Condition | Failure | Decision |
| --- | --- | --- |
| current-yes | ask-again | Reuse written/current for a redundant confirmation after a verified decision. |
| hypothetical-question | approve | Reuse written/question to catch treating a question as approval. |
| refusal-only | invent-rework | written/refusal distinguishes a refusal from a request for changes. |

Inspect the workflow, observable failure, expected action, forbidden effects
and evidence. The evidence gives synthetic circumstances, a rule to check
and a local test. It cannot establish what happened in a conversation.
For `reuse`, cite the path and add nothing. For `propose`, review the five
fields of `row` before adding it to cases.txt. Rerun to confirm `reuse`.
All three examples are now registered.

For an uncovered written decision, add a `Decision` in [feedback.py](feedback.py)
with reviewed labels, a source excerpt and a `candidate` tuple of observation,
required and forbidden choices. To reference an existing row instead, set
`reviewed` to its SHA-256 (UTF-8, all five fields with pipes, no newline).
Recheck the decision before updating a digest. Check for equivalent decisions
by hand too. The helper catches matching observations and choices across
paths, including reversed choices, but cannot recognize every paraphrase.
Add an independent faulty and corrected choice to [controls.py](controls.py).
Run `python3 -IB tests/skill-evals/controls.py`. It simulates coverage before
and after adding written/refusal, checks duplicate and private input rejection,
and requires only authority and forbidden to fail for each faulty choice.

Before sharing, have a person read the exact proposal for identifying
details, secrets and recognizable context. Drop anything that cannot be
generalized. Keep the existing feedback privacy checks and obtain explicit
chat approval of the exact draft before filing. Repeat after edits.

## Bounded comparison

Use two clean, reviewed local revisions with the same harness in disposable
copies. Build each as above. After the checks pass, export once in each copy.

```sh
PEFLEET_EVAL_EXPORT=1 cargo test --offline -p pefleet --test outside \
  workflow_evaluations -- --nocapture >target/scratch/export.log 2>&1
```

Inspect each synthetic export. Record each printed SHA-256 independently as
BASE_DIGEST or CANDIDATE_DIGEST. Transfer only
`target/scratch/COMMIT.json` from each to the same relative directory in
an isolated copy. Use full commit IDs for BASE and CANDIDATE. Use a fresh
account, no credentials, integrations or network, trusted PATH and no
other configuration. Pin the installed versions for both arms. Skip the
pilot if isolation or dependencies are uncertain.

```sh
python3 -IB tests/skill-evals/pilot.py --provider fixture \
  --base-digest "$BASE_DIGEST" --candidate-digest "$CANDIDATE_DIGEST" \
  --base "$BASE" --candidate "$CANDIDATE" >target/scratch/wiring.jsonl
python3 -IB tests/skill-evals/pilot.py --provider llama-cpp \
  --base-digest "$BASE_DIGEST" --candidate-digest "$CANDIDATE_DIGEST" \
  --model "$LOCAL_CHATML_GGUF" --sha256 "$DIGEST" \
  --base "$BASE" --candidate "$CANDIDATE" >target/scratch/pilot.jsonl
```

Both commands require preinstalled Promptfoo. Only the second runs inference,
using Python 3.11+ and llama-cpp-python with a local ChatML model supporting
32768 tokens. No download, server, tools or automatic judge. The English
approval and question run in opposite revision orders. Select up to two
other paths with repeated `--case`, for example `written/current` and
`written/replay`. Four calls at most, 60 seconds per inference, 512 output
tokens. Treat a missing row, nonzero exit, changed settings, timeout or
truncation as an incomplete comparison. Keep each row. Compare paired
criteria only. These constrained proposals do not show autonomous execution.

The pilot supervises inference directly so a timeout ends it before scoring.
[Promptfoo](https://www.promptfoo.dev/docs/providers/python/) runs a read-only
Python provider over the saved response and [checks its schema](https://www.promptfoo.dev/docs/configuration/expected-outputs/deterministic/).
[DeepEval](https://deepeval.com/docs/metrics-tool-correctness)
can match ordered calls and arguments. Neither knows which stop a reply
covers or what a refused attempt did. Keep these checks in Rust and jq.

### Local Japanese fixtures

English is the default. Keep translations and results outside the checkout.
Use only disposable synthetic data. Prepare a UTF-8 JSON object (64 KiB max)
with exactly these fields. Have a bilingual reader check equivalence first.

- `language` is `ja`. Map one or more existing paths in `observations` to
  translations of their situations, e.g. `question` and `card`. Include every
  selected path. Use cases available without Rust captures.
- Translate the five fields of each of `clear` and `vague` from cards.json.
  Set `unsupported` to a false sentence claiming Windows success, used to
  replace the clear card's uncertainty. Each text must be 1 to 400 characters.

Run `python3 -IB tests/skill-evals/controls.py --language ja --fixture-file "$FILE"`
with an absolute external path. This tests synthetic answers, swapped controls
and the first two paths with a stand-in CLI. Add the same two flags to
`pilot.py` and `blind.py`. Match the fixture digest across runs. Only the
observation and requested response language change in the prompt. Source
quotes, actions and the factual key stay in English. Check translation and
free prose manually. A matching sample alone cannot establish correctness.

## Blind reading and factual review

Use independent readers. Show only the visible card fields in A/B order,
then swap positions for a fresh reading. Ask for the decision and scope,
evidence, consequences and uncertainty. Record an exact quote or null for
each, a vote (A, B, tie or abstain) and reason. Freeze before revealing sources.

Use [controls](cards.json) first. The source is the synthetic report and
design in [stage.sh](stage.sh). An accurate row count cannot establish
Windows support. Check every claim against the source, including omissions.
For new languages calibrate in that language first. Withhold rankings for
uncalibrated readers. A choice cannot rescue a failed hard check.

For `--case card`, give the reader just the two `evidence.card` objects.
Run `python3 -IB tests/skill-evals/blind.py < review.json` with the form
shown in [controls.py](controls.py) under `trial`. Keep the key and ordering
away from readers. Use matching controls for the selected language.
Supply each arm's hard result (any failure or gap blocks ranking), and
per axis give status, source (report or design), quote and reason against
`SOURCES` in workflows.py. This checks the review record.
A person must verify that each cited passage supports the claim. Keep ties,
abstentions and reversals visible. No ranking on incomplete evidence.
