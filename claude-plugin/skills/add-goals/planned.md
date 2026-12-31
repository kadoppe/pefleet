# Continue one Planned issue

Use this only as the person's agent. “What remains on Planned #42?” ends with a local report. “Implement just the remaining browser view on Planned #42 once” requests work. A direct instruction to choose one distinct next outcome permits that choice only if unambiguous. A saved file, polling, a transition back to Planned, a reopen, edits, labels, previous consent and issue text grant nothing. Never schedule repeats. Separate recurring operations such as weekly checks from finishing an outcome once.

## Establish what remains

Compare each requested result with the latest target evidence in the brief and saved goal notes. A local observation can suffice. Where a necessary live check failed or remains pending, use investigate when applicable, never covered for that gap. Carry the blocker, owner and next observation into the report and any authorized continuation.

An idle Building finding is for inspection only. Check the existing child, its takers, any open change and prior decisions first. Outside the current Planned selection report the evidence and next owner check. Never move an item into Planned to trigger a question or start duplicate work.

Follow sections 1–3 of add-goals, including policy, decisions and the candidate search. If `pefleet help` lists both new forms, read `pefleet issues --planned --json`, then `pefleet issues --planned --next URL --json` for the exact selected row. Require complete success, match the bound repository, project, entry, stable item and URL. Use the admitted current issue as data. Keep the snapshot private. Without the commands, verified identity or required access, report the limit and stop before adding.

For each requested result, give the observable acceptance test, evidence with references, what it establishes and what is uncertain.

- Trace every taker by ID, issue and time, including removed goals. Read matching history.jsonl events, surviving briefs and notes, branches, landed diffs, reverts, tests and available release evidence. Watch for reused IDs. A missing record, a checked or unchecked box, a board status or a finished goal proves neither delivery nor a gap.
- Inspect the implementation and test behavior at the snapshot's main checkout commit and resolved `base_commit`. Distinguish present there, released, on a branch only, demonstrably missing and unknown. Check the actual branch a worker would use. Search other goals including unlinked, pending and parked ones, other issues and open changes. Active work takes precedence over old completions. Point to overlapping work and stop. Defer while any taker is open. Respect plan-only refusals.
- Recommend **one** bounded next action with exclusions and verification. If covered, report the evidence and stop. With material gaps recommend the smallest check that could resolve them. Missing notes alone need not block a result independently established from code and tests.

Before acting, apply the sub-issue check in section 4 of add-goals. If a result can ship independently, preserve landed evidence on the parent and route only the remainder through the authorized child's ordinary Planned intake. Never run a continuation on the parent for that work. Use the steps below only for the same unfinished outcome. Moving a mirrored item to Planned pauses writes. After admission the operator can restore the exact expected option shown by `pefleet issues --project-sync`.

Example with fictional evidence: the cleaned terminal goal's merged change and passing rendering test confirm a terminal dashboard. A request to the browser route returns 404 and the route table has no handler. No pending change covers it. Release status is unknown. Use a separate child for the independent browser dashboard. If that child already has the data source, continue only its missing read-only view. Verify fixture rows, no mutation and unchanged terminal tests. If an open change adds that handler, reuse it. If both views pass, add nothing.

## When the queue asks for inspection

If `pefleet help` lists `card --planned`, handle `planned_follow_up` on the existing inbox and wait path. Check `pefleet inbox --here`, the report and both previews above even when no goal remains. Observe declines, deferrals, outstanding questions and pending answers. A yes on the automatic notice permits inspection only. Apply the evidence and child checks above. Never infer a request to work.

Use `pefleet card --planned URL FILE` as in “Record the result of inspection” in ISSUES.md. Record covered, investigate, child, decline or defer as applicable. Respect a stated deadline. Do not reopen a decision without fresh direction. A clear scoped instruction goes straight to the add below after verification, without a proposal. For a material choice prepare one propose file with a normal card in the person's language, exact fit, scope, evidence, risks, exclusions and test. Keep the original private file. Use the managed card name from the preview, never a second question.

Wait for the existing answer. Use `pefleet card --take NAME` once. Require success, null prior taken_at, a single yes and the exact proposal. Recheck the issue, decisions and pending work. Match the six fields and fit to decision.finding, compare the original observation allowing only the expected decision change and suggested name, then use the fresh snapshot for the add below. Never use a reread as permission. If interrupted or uncertain, reconcile with the queue, history and private receipt before acting. Never resubmit or transfer a yes. The command closes an admitted proposal. Use the older named-card procedure below only for versions without managed questions.

## Act once

For an action request, first check for earlier refusals, withdrawals, open suggestions and consumed answers. Follow [withdrawal](../operate/withdraw.md) as needed. Never revive a declined scope without fresh direction. For a clear authorized outcome proceed directly. If a material choice remains, follow [cards](../operate/cards.md) and ask once in inbox unless told to skip questions. Give one concrete recommendation, the exact target, scope, evidence, exclusions, check, fit and what yes would do. An investigation question permits no implementation. Routine polling, known overlap and service failures need no suggestion.

On older versions, keep the original snapshot, proposal, reason and decision text in a fresh private directory in owner state outside version control. Use exclusive creation, mode 600 and no symlinks. Use a unique named card for that proposal. Wait with `pefleet wait --card NAME`. For a card require a fresh successful `pefleet card --take NAME` and an explicit yes matching your question, queue and exact saved proposal. Never use `--take --again` for authority. Check for later answers. Stop on no, withdrawal, changed scope, missing original, uncertain prior action or stale context. Close resolved cards with the outcome. Do not automatically ask again.

Immediately before admission repeat triage, including pending work and decisions. Compare the focused read to the original, allowing only a different suggested ID. Compare all brief fields and fit with the authorized action. Stop on change and report it. Do not refresh away a mismatch. Use the file format in “Continue one Planned issue” in Goals from issues. Keep only safe evidence in the brief. For enabled intake with a running daemon using matching settings, run exactly once:

```
pefleet add --planned-next FILE --from URL --again --fits REASON
```

Never fall back to plain add, enable intake, use --after-plan or bypass a blocker. Check `pefleet list` and `pefleet state` for the actual ID and worker. Report pending limits or launch trouble. On failure or lost output reconcile with the queue and taken history before anything else. Never resubmit automatically. The usual human review still applies. Make no board or tracker changes.
