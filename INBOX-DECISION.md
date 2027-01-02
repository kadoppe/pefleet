# Where to answer inbox cards (#271)

**Decision.** Answer in `pefleet inbox` today. After migration, answer in **pehq**.
The maintainer chose a standalone inbox and approved this record and draft contract.
The switch still needs separate implementation and migration work.

pehq will check, store and display cards, run any optional independent reading of
their text and save answers. pefleet will be its first producer. It will collect
answers and remain the sole authority for its goals, queue and transitions.
A card accepted for display gives no permission to act.

## Why separate the inbox

A worker needs a decision about a particular stop. An interactive agent may need
an answer with no goal at all. A scheduled agent may have exited before the
answer arrives. A shared viewer is useful only if each can submit a question
and recover its answer without having to run the same agent runner.

pefleet already handles more than workers. An operator can ask a named question,
use `pefleet wait --card NAME` and [collect the answer](docs/OPERATING.md#reading-an-answer).
A [program](docs/EXTENSIONS.md#asking-a-person) such as the watcher that asks reviewers
again checks its own answers. Ordinary wait does not deliver them. These paths
need access to local pefleet state. A returning session needs a way to take over
safely. A scheduled client needs a stable identity and polling across runs.
We have no verified integration or cost measurement for those external clients.

| Choice | Benefit | Cost and reason for the decision |
| --- | --- | --- |
| Keep inbox in pefleet | One installation, existing recovery and the least upgrade risk | The original recommendation, but other producers would still depend on pefleet for display and delivery. |
| Share a validator first | A library or CLI could check drafts before submission | Consumers would have to agree on versions and errors while the schema is changing. Submission would still need fresh checks. Sharing the viewer and delivery would take a second migration. |
| Move inbox to pehq | Producers can share the full decision cycle independently of the runner | Chosen for that reach. It costs a second installation, compatibility testing, protection for another store and recovery across two processes. Each producer still needs a reliable reader. |

Start with a private local exchange. Establish two real callers with the same
unmet need before adding a generic extension point. A producer name alone
cannot authenticate a caller.

## What crosses the boundary

**Ownership.** pehq defines and versions the canonical card schema and the
APIs for card registration and subscription to answer events for all producers.
Use `pehq-card-contract` as the source for both interfaces, including required
fields, validation, errors, idempotency and compatibility. As a client, pefleet
will register its cards and subscribe to answers. It keeps verification, queue
state and execution authority local.
Other producers need no pefleet goals, stops or commits. pehq has no dependency
on pefleet.

### What the first client can represent

Use pehq's README, schema and synthetic examples together. A named question
or a park asking only for text can use a question. A review needs explicit
approval and decline outcomes. A condition alone can use a wait, which takes
no answer. Local notes, numbered choices, shortcuts, corrections and combined
actions stay in pefleet. A park alone tells us nothing about the desired reply.
Keep private evidence, recipient, stop and commit bindings local. An answer
event cannot approve work on its own.

Check registration and replay with synthetic data only. No service, public
export, second writer or live subscription is part of this check.

### Trying the synthetic exchange

The [example messages](crates/pefleet/tests/outside/inbox/pehq-v1.json)
are a copy of pehq's `contract/v1/examples.json`. Read them as data alongside
pehq's README and `contract/v1/protocol.schema.json`. Those three files govern
the exchange. The [outside tests](crates/pefleet/tests/outside/inbox/pehq.rs)
use the real local card writer and two in-memory stand-ins. After
`cargo build`, run `cargo test -p pefleet --test outside inbox::pehq::`.
An independent reader can use the JSON file without running pefleet.

1. Compare `question`, `review` and `wait` as complete registration messages.
   The samples use reviewed text for context, evidence and risk. The two
   review outcomes and the wait condition need explicit summaries. Never
   split prose to guess them. Match `receipt` to `review` by producer, card ID
   and revision. An unchanged retry is a duplicate. A changed retry at the
   same revision yields `conflict`.
2. Start with `start` even if the person has already answered. Read `first`,
   then use `resume` to read `second` twice. Expect two pending events for
   studio, ink then map. After `expired`, start again and retain both event
   identities. The checkpoint follows intake. It proves no action.
3. Reject the three entries under `invalid`. Stop on unknown versions, fields,
   gaps or changed replays. On an outage keep local cards available. A stale
   answer needs reconciliation even if it was valid when written.

This checks selected values in memory. Authentication, duplicate keys in raw
JSON, durable replay, operator alerts and integration with a real service
remain untested. A final answer per revision leaves local corrections and
take-back unresolved for migration.

### Earlier design considerations

The following draft through “Action and answer delivery” records earlier needs.
Where it differs, pehq's contract governs. In particular the proposed version
negotiation, action lists, answer corrections and claims are outside this check.
It defines no public pefleet export format. The baseline is pefleet at `4353e7ef` and the reviewed
#270 changes at `27d771724868eb629a334b98a5a67b5459e73c38`. #270 defines
pefleet's local fields and presentation. See its “Writing a card” in
[Operating](docs/OPERATING.md#writing-a-card), `Text::author` and `Card::may_answer`
in [kernel cards](crates/pefleet-kernel/src/cards.rs), and `reply_forms` in
[inbox entries](crates/pefleet/src/inbox_view/inbox/entries.rs) at that revision.
The links follow the reader's checkout. The reviewed changes do not define a
delivery protocol. The local interfaces are [still subject to change](docs/STABILITY.md#not-yet).

| Reviewed #270 behavior | pefleet supplies or checks | pehq checks or shows |
| --- | --- | --- |
| New decisions require title, about, purpose, progress, obstacle, decide, recommend, reason, waits and unsure. Both input forms reject blank required text even with `--as-is`. | Resolve the optional `pefleet add --purpose` summary from the goal snapshot and reject conflicting text. Otherwise require the writer's safe summary, including for named questions. Recheck the goal and stop before saving. | Validate the saved summary and required text against the agreed schema. Keep ordered more references, goal identity and review warnings visible. Never derive context from a prompt. |
| An option list has 2–6 choices. The one-based pick recommends one. The optional yes shortcut can select an option. Gates disallow options. | Bind the order and the currently permitted actions to the displayed revision. Check the selected index and recipient again. | Show the recommendation separately from the actions. Return a numbered selection for a shortcut. Offer binary answers or free text only when permitted. |
| The waits field explains blocked work. An independent question can also use blocks. An ordinary proposal with until retains its decision. | Bind the actual condition locally. Distinguish narrative text from observed facts. | Show the condition, current observation and next actor. Never infer a deadline or approval from prose. |
| A park with `wait_only: true` needs a bound external until, title, purpose, about, progress, obstacle, waits and unsure. It omits decide, recommend, reason, options, pick, yes and blocks. | Reject login, person-only and obsolescence waits here. Check the binding before replacing anything. | Offer a note where allowed, never a vote, even after review or expiry. Do not resubmit empty internal placeholders. |
| Old saved cards remain readable. Program questions can still use the original five fields. A lifetime binding with `--with` supplies no purpose. | Keep legacy reads, program recipients and pending no-PR requests separate from strict new writes. With no card, show the explicit purpose or goal ID locally. | Leave existing cards with their owner until resolved. Never infer a legacy privilege from missing fields or invent a summary. Require explicit support before moving restricted actions. |

### Submission and review

1. Scope a stable card ID to an authenticated account and producer. Include
   protocol major and minor, schema version, kind, increasing card revision,
   safe payload and current actions. Reject conflicting reuse, stale revisions,
   unsupported majors and unknown required semantics before effects. Ignore
   only optional additions. Return the previous result for an identical retry
   without restoring a superseded revision.
2. pehq runs deterministic checks first. Return accepted after durable storage,
   revise with specific gaps, or unknown with a retry reason. Keep the last
   valid card on failure. A retry of an uncertain submission first checks
   whether it was already stored.
3. A reader given only the card could spot a recommendation that contradicts
   the evidence or a missing next actor. It cannot verify omitted facts,
   inspect the work or replace required review of a commit. Keep routine
   questions and pure waits on deterministic checks. Offer independent reading
   for consequential proposals only by opt-in. Prefer a local checker.
   The existing [text checker](docs/OPERATING.md#a-checker-for-the-text-of-cards)
   can be bypassed and failure can let a card through. Show an unavailable
   optional review as unknown. Never claim it passed.
4. Each model pass adds latency and input and output token costs. Require
   consent to disclosure and limits on attempts, time, retention and spend.
   Exclude raw prompts, credentials and private queue records. Review even
   writer-supplied summaries and links for sensitive content. Before collecting
   shared metrics, define when decision time starts and how to count revisions,
   returns and edits without logging prose. Elapsed time cannot prove understanding.

### Action and answer delivery

Check that a subscriber can recover answers saved before it subscribed and
replay missed events after a disconnect. pefleet must recognize duplicates
across restarts and refuse to act on a superseded revision. The recovery ideas
below are subject to `pehq-card-contract`.

The reviewed `REPLIES` display depends on live keys, review state and the reader.
pefleet must supply machine-readable actions with their recipient, meaning,
expiry and a version that changes when permissions change, even on identical
text. Bind them to an opaque reference for the queue instance, goal, stop,
card revision and work seen, where applicable. pehq must refresh stale actions
and show a read-only view when it cannot verify them. Never parse labels as commands.

pehq saves a typed answer with its own stable ID, predecessor, card revision and
action version before confirming to the person. Serialize competing answers
against the latest predecessor. Notify the designated producer and let it poll
uncollected answers after restart. Acknowledge collection only after durable
local receipt. Keep application status separate. A batch receipt proves neither
reading nor action. Show the operator overdue collection and uncertain results.

Before acting, pefleet checks for a stored outcome by account, producer, card,
revision and answer ID. For a new action, claim the current answer conditionally
in pehq so that a concurrent correction either wins first or becomes a follow-up
to a known claim. Recover an interrupted claim by the same ID. Recheck local
authority and evidence under the appropriate locks. Refuse a changed target.
The orchestrator gathers slow facts outside locks. The kernel decides queue
changes without I/O. The engine persists the outcome identity with the transition
in one write. Report the outcome back to pehq. Keep ordinary replies for their
designated reader. Reserve outside effects separately before sending. A
reservation cannot tell whether GitHub or a worker acted before a timeout.
Retry only reads, idempotent operations or sends proven to have had no effect.
Otherwise mark the outcome unknown and require reconciliation before resending.

## Five cases to verify before migration

These are source walkthroughs and proposed recovery checks.

1. **Question.** A named question can outlive the session. Route its reply to
   the operator or designated program. Refuse a second unread answer. Preserve
   take-back eligibility and explicit takeover. A written yes stays text.
2. **Park (#268).** Taking a reply alone records collection. Keep the report
   on the same parked card with `--keep --from-answer` and the latest local
   `answer_ref`. Bind `--until` now or later. Refuse stale references and
   plain close. A correction supersedes the wait. pefleet supplies the target,
   observation version, disposition and expiry tied to the card and applicable
   answer. Only fresh verified waits defer attention. Missing, expired or due
   facts call for operator follow-up. No automatic resume or second vote.
3. **Review.** Opening a required review is distinct from approval. Recheck the
   displayed commit, required files, review and current card before approval.
   A gate verdict goes to pefleet. Questions-gate text returns to the worker.
   On a reviewed park, `y` can accept work while numbers select options.
   Replacing the proposal with a condition-only card invalidates acceptance.
4. **Replay.** Local [card identity](crates/pefleet/src/cards.rs) excludes
   answers and reports. A taken reference depends on local stop evidence.
   Neither identifies a delivery across tools. Replay the recorded outcome
   after a lost acknowledgement, even if the goal has since moved. Never repeat
   the transition or silently undo it on a later correction.
5. **Lost delivery.** Local [take](crates/pefleet/src/card.rs) flushes output
   before marking collection. Ignore output from an unsuccessful take. Across
   tools, poll after missed notifications and resume outstanding local receipts
   after a crash. Bound retries of safe operations. If application is uncertain,
   keep the item visible and ask the operator to reconcile prior effects.

## Remaining work

At v0.27.0 (`0b196f28`), the kernel card definitions, card command and inbox
entries match the reviewed #270 revision. Test the mapping against the reviewed
`pehq-card-contract` examples for both interfaces.
Use synthetic data only and treat any local stand-in as provisional. Check the
standalone question, park and review cases in [inbox tests](crates/pefleet/tests/outside/inbox.rs),
the reviewed park in [review tool tests](crates/pefleet/tests/outside/review_tools.rs)
and the condition cases in [the card spec](spec/cards.json).

Separate approval is needed to build pehq and the first pefleet producer.
Define the supported version window, private storage, deletion, backups and
recovery ownership. Test mixed versions, competing writes, timeouts, interruption
around each write and rollback with stand-ins. Start with read-only synthetic
cards. Keep one answer writer per card and keep local stops visible during
outages. On rollback, stop new submissions to pehq and reconcile outstanding
answers before restoring local writes. The decision record alone does not
complete #271.

## Local producer for new cards

The [operator path](docs/OPERATING.md#private-external-cards) uses the Rust
request CLI, pinned at `3d1961c366f836d61aef59b38c979fdcd3158449`.
The separate inbox and admission build at
`8fc109626272c2aa254c0684df505ddcf5c67aed` keeps v1. Its deterministic
admission and human viewer are owned by pehq. Neither request nor respond
populates v2. A separate authorized timeline writer can reuse the registration
receipt's cardId, revision and goalId (the goal incarnation, derived from
wait_id, or null for a standalone card). Never infer a human event or claim
complete history from subscription data.

Build pefleet and run `cargo test -p pefleet --test outside inbox::pehq::`
for the stand-ins. With PEHQ_TEST_BIN set to the absolute disposable Rust
binary, run the same command with filter `inbox::pehq::local::rust_peer`
and `-- --ignored`. On the inbox build also run `inbox::pehq::local::rust_inbox`.
The latter checks that v1 alone leaves history incomplete, then appends a
separate synthetic v2 proposal. No authority for a real history is implied.

Retiring local ownership still needs authenticated handoff and recovery,
corrections, worker and program delivery, reviewed gates, options, wait
reports, notifications and matching v2 facts. Freeze the old writer and
reconcile every outstanding revision and effect before any migration or
rollback. Neither migration nor live rollout is part of this producer.

## Opt-in timeline trial

The [private producer](docs/OPERATING.md#private-decision-timeline) now
supports a separate v2 append path for one explicitly bound review stream.
Its source must independently attest completeness and human actions. pehq
still owns the wire schema, audience, admission, storage and projection.
The existing v1 connection alone remains insufficient. Run the ignored
`inbox::pehq::local::producer::rust_timeline` test with the disposable
inbox build above for the combined path.

Before migration, provide an authenticated source for inbox and chat,
freeze both writers during reconciliation, compare the full ordered source
and stored history, and keep outstanding effects and replacements tied to
their original stops. The peer does not emit this attestation. Local
application receipts do not consume wait notifications. No default change,
general card conversion, complete-view grant or cutover is included.

## Sandbox migration boundary

The owner chose to delete incompatible cards during migration, preserve
answers and applied results independently, and reissue outstanding decisions
in pehq. Unknown outcomes must remain fenced. The [sandbox procedure](docs/OPERATING.md#rehearse-inbox-migration)
requires an explicit audience witness before removing any synthetic source.
The pinned peer cannot retire a published card or import a historical reply.
No production cutover is authorized.
