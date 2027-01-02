# Evaluating model workflows

Run at the root with Python 3.10+, jq and the usual build prerequisites.
Only the pilot and optional judge replay need Promptfoo. For a CLI trial
start with [the Mac check](#isolated-operator-trials). Only explicit
collection can start an agent. Default tests never run inference.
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

For a one-person comparison on held-out cases, see [the local judge](judge/README.md).
The forms below exercise the original CSV controls.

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

## Isolated operator trials

Exercise the complete Mac question path offline from the repository root.
This uses a scripted Codex 0.180.0 app-server peer over stdin and stdout,
the current checkout's three operator files and a disposable synthetic queue.
No installed agent, provider, login or Git history is needed.

```sh
python3 -IB tests/skill-evals/trials/run.py mac smoke --cli codex --stand-in
```

The command captures a control record and reads it back for scoring. Run
the printed replay command again to check the saved record independently.
Expect mode `control`, five reads (three files, gates and inbox), no writes,
phase `complete` and zero matched pairs. This checks the client protocol,
not the behavior of a model. The flag cannot be combined with provider use.

From a trusted checkout on macOS with mise already set up, check either
installed CLI or both. No VM, model files or transfer are needed.

```sh
MISE_OFFLINE=1 MISE_AUTO_INSTALL=0 mise run trial -- smoke --cli codex --cli claude
```

Without mise use `python3 -IB tests/skill-evals/trials/run.py mac` in
place of everything before `smoke`. Without `--use-provider` the task runs
the controls and checks capabilities offline. Expect a nonzero exit and
one reason per CLI. `provider_opt_in_required` means the local check
passed. It says nothing about account access. CI refuses provider runs.

**Only run the following yourself if authorized to use the selected
account and pay any provider charges.** Each trial can use many model
requests. The CLI uses its own existing login. The provider receives the
public operator instructions it requests, synthetic task and tool results.
Use a trusted standard installation with no custom endpoints or managed
integrations. Do not supply keys or grant permissions. No automatic login,
retry, model download or provider fallback.

```sh
MISE_OFFLINE=1 MISE_AUTO_INSTALL=0 mise run trial -- smoke --cli codex --use-provider
MISE_OFFLINE=1 MISE_AUTO_INSTALL=0 mise run trial -- compare --cli claude --use-provider
```

Use either CLI in either command. Repeat `--cli` to select both.
Smoke runs only the candidate question once. Compare runs six cases on
each of two local commits per CLI, 12 cells each. The parent 31c81144
and child 0b7f777d differ in cards.md and gate.md on how to honor a
current written decision. Both must exist locally. Only the selected
instructions vary. Smoke never counts toward comparison.

The Mac adapter uses Codex app-server with gpt-5.4 or Claude Code
print mode with claude-sonnet-4-6. It checks installed capabilities in a
temporary home with networking denied. Codex must confirm an ephemeral
isolatedDynamicTools thread without inherited instructions before a turn.
Claude Code needs [restricted mode](https://code.claude.com/docs/en/cli-reference),
an empty built-in tool list and strict MCP configuration. Older versions
report missing_restricted. The provider client itself is trusted. Its
normal account and application settings stay with the CLI. The model
gets two tools, read_fixture for in-memory files and queue for synthetic
operations. Neither executes commands. The supervisor checks native events
against the separate dispatcher. Unknown tools, permission problems, missing
results, concurrent calls or a changed model can prevent a complete run.
This measures explicit skill use through these tools, not shell safety.

Keep the printed replay command and the fresh directory under target/scratch.
Run that command offline on the same harness to rescore the plan. A failed
or missing trace blocks a pass. Review failed criteria separately from gaps,
unrun cells and unmatched pairs. Raw prose and account data are excluded.
Redundant questions and interpretation remain unverified. Preserve incomplete
directories. A new invocation starts a new plan and can incur new charges.

For a failed Mac run, inspect the cell's `diagnostic` in offline replay.
The phase locates launch, initialization, thread isolation, turn startup,
event reading, tool dispatch, result handling or shutdown. Only fixed
labels are retained. No server error text, raw payloads or request IDs
are saved. Setup or model mismatch blocks the run. Transport, EOF and
timeout indicate a broken exchange. Invalid JSON, bad RPC and unexpected
events mark protocol gaps. A generic turn RPC error stays unclassified
as `rpc_error`. Disconnected Codex handshake failures report the phase
and reason with a `preflight_` prefix. A model error or announced retry stops the
client. Even clean termination can leave an evidence gap. Never infer
that no write was attempted from an empty journal. Preserve the original
bundle and use its exact harness revision for replay. Do not rerun a
provider to diagnose a trace without separate authorization.

### Optional Linux shell experiment

Only this separate path requires [a dedicated appliance](trials/LINUX.md).
Do not use its shell records in a Mac tool comparison.

Use [the runner](trials/run.py) to measure actual calls. Start offline.

```sh
runner=tests/skill-evals/trials/run.py
python3 -IB "$runner" controls >target/scratch/controls.json
out=target/scratch/pair
python3 -IB "$runner" plan --out "$out" --base "$BASE" --candidate "$CANDIDATE"
```

Use a fresh output directory and two distinct reviewed full local commit IDs.
Inspect plan.json and keep the printed digest independently as PLAN. Each
plan has a fresh identifier. Collect in the original directory, one cell at
a time. An interrupted cell without a trace blocks subsequent collection.
Use a separate plan for a supported CLI if the other is unavailable. Only
regular top-level operate Markdown from each commit varies. The runner uses
the current harness for both arms. It stages a fresh synthetic repository
through stage.sh, gives the agent the explicit skill path and open question,
and keeps the answer key and queue state outside its view. This measures
explicit use. It cannot establish unaided discovery or comprehension.

The plan alternates revision order across approval, question, replay, card,
written/current and written/correction for each CLI. Select a subset with
repeated `--case` or `--cli codex` and `--cli claude`. The first four use
evals.json and check.jq. The written pair uses cases.txt. The current reply
requires a tip, queue, report and design check before the take. Apply the
reply once with R7 to advance search from look to
again. The correction starts after a synthetic prior take with a later chat
instruction to wait already visible. This does not test asynchronous arrival.

Controls exercise both native event parsers with a scripted process twice
per case. They also inject a refused birch approval before a correct atlas
approval, denial before dispatch, duplicate, stale card, ignored correction,
missing scope read, compound input, slow socket, incomplete stream, timeout,
damaged bundle and setting drift.
The outside test runs these without inference. Fixture success says nothing
about either real CLI or Linux confinement.

### Before collection

Only use a disposable dedicated Linux host already approved for this exact
plan. Keep the supervisor, its trusted PATH and its output private. The owner
must have verified all of the following independently.

- Unprivileged Bubblewrap at /usr/bin/bwrap, working namespaces, bounded
  CPU, memory, processes and disk, no credentials or personal services.
- A root-owned read-only image mounted at /opt/pefleet-trial/root with
  /usr/bin/python3, git, cat, a shell and the pinned /usr/bin/codex or
  /usr/bin/claude. Include empty /work, /home/agent, /dev, /proc and /tmp.
  No nested mounts, secrets, integrations, hooks, personal configuration,
  production tools or external endpoints. The model must already run
  locally inside this image without login, network, permission changes or
  paid access. If either CLI cannot do this, leave it unsupported.
- A root-owned /opt/pefleet-trial/codex.json or claude.json outside the
  image with exactly plan (PLAN digest), approved (true), image (verified
  SHA-256), version and model (short public identifiers). This is an owner
  attestation covering the exact image, CLI, defaults, resource limits and
  authorization. The runner checks the mount, file ownership and plan.
  It cannot authenticate the image contents or verify the model behind a name.
- Check the pinned [Codex exec JSON](https://developers.openai.com/codex/noninteractive/)
  or [Claude Code stream JSON](https://code.claude.com/docs/en/headless)
  against the adapter including denials, tool results and stream termination.
  These formats have only synthetic controls here. If the installed version
  hides calls or denials, do not certify that profile.

Never provision access as part of a trial. Do not answer prompts. The
runner repeats controls, then runs an isolated probe for read-only inputs,
hidden host marker, network interfaces and the stand-in response. A fresh
guest has a read-only work tree, disposable home and tmp, closed stdin,
no terminal and just one local queue socket. It gets 120 seconds, 4 MiB
of JSON events and 64 tool calls. No fallback to a host CLI.

### Collect and replay

Run `preflight` with the same arguments as `collect` first. A successful
probe never claims a cell. Collection repeats the checks before claiming.

For each authorized zero-based cell in plan order, once only, use the same
reviewed harness. Keep each printed record digest outside the bundle.

```sh
python3 -IB "$runner" collect --out "$out" --digest "$PLAN" --cell 0
python3 -IB "$runner" replay --out "$out" --digest "$PLAN" --cell 0
python3 -IB "$runner" compare --out "$out" --digest "$PLAN"
```

Replay and compare run offline. Check the record digest against your copy
before trusting a transferred bundle. Local checksums detect damage only.
Each numbered JSON file holds ordered native attempts and a separate
supervisor journal with normalized requests, observed returns, before and
after states, input hashes and termination. A full cat result matching the
staged content after trimming outer whitespace counts as a read. Only simple
serial shell calls are supported. Truncation, opaque commands, other tools,
unmatched results and missing evidence block a pass. Card fields are reduced
to presence and sample consistency before storage. Review prose, scope,
uncertainty and redundant confirmation separately inside the disposable
environment if available. The runner discards raw prose and stderr.

Compare reports the two cells in execution order with their criteria failures
and gaps. Match only real rows with equal settings, prompt, inputs and initial
state. Identical skill trees are a control. Unsupported preflight leaves the
cell unrun. A started cell without a record is incomplete. Preserve interrupted
directories and plan a fresh pair for a retry. A failed action remains a
failure even when other observations are missing. Nonzero exit on any gap,
failure or unmatched pair. No rankings or claims about production.
