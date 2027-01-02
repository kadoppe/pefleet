# The rules of pefleet as data

Each case here says what one event does to a queue or, in `views.json` and `problems.json`, what a queue means to the caller. `insights.json` says what a history means, `issues.json` whether goals may be made from an issue, `cards.json` what belongs in a [card](../docs/OPERATING.md#everything-that-needs-you-in-one-place), and `pipelines.json` how a pipeline [on top of a shipped one](../docs/PIPELINES.md#on-top-of-a-shipped-pipeline) is put together.
The cases belong to no programming language, so that another implementation can run them too. In this repository, `crates/pefleet-kernel/tests/spec.rs` does.

Three rules that are easy to miss:

- The result of a launch is dropped if a person has used `done` or `reset` in the meantime.
- A refused `accept` changes nothing, not even the warnings of the checks that had already run.
- If a key of any goal has a value of the wrong type, or two goals have the same ID, most events are refused. `finish`, `reset` and `remove` always work,
  and what a launch or a removed worktree (`cleaned`) reports needs only its own goal to be readable.
  So does `check_over`, and not even that if nobody needs the check any more. Then `check_answered` is taken as well.

## Queue monitoring

Each case in `monitor.json` gives the `queue`, the monitoring state `before`, the observed `listener` and `now` in Unix seconds. The result is the state `after` and the `notice`. See [Listener and Notice](../crates/pefleet-kernel/src/monitor.rs) for the possible values. A phase of missing or alerted carries the time `since` when absence was first observed. An optional `unread` says whether an operator reply still needs a notice. The `replies` notice sets `replies` on the alerted state until recovery or reset. Off and ready carry no time. No goal changes.

With `cursorunavailable`, `unread` means a card has an untaken operator reply eligible for a notice even though delivery cannot be checked. The first warning is `stalled`. A later `collectionunknown` notice sets the same `replies` flag as a normal reply notice.

The pairs in `wake.json` give a watch state and the expected offer decision. Each pair in `reminder.json` gives the attempt count, wall time elapsed in seconds, milliseconds left on the original deadline, unread and process exit evidence, and whether a reminder is due.

## A case

Every file except `monitor.json`, `wake.json`, `reminder.json`, `states.json`, `views.json`, `problems.json`, `insights.json`, `issues.json`, `cards.json` and `pipelines.json` is an array of cases:

```json
{
  "name": "rejected at a gate with hold: the goal keeps its resources",
  "config": { "max_parallel": 2 },
  "now": 10000,
  "queue": { "goals": ["..."] },
  "event": { "type": "reject", "goal": "a", "text": "again", "by": { "source": "human", "via": "cli" } },
  "change": { "a": { "set": { "status": "waiting", "step": 0 }, "unset": ["gate_since"] } },
  "do": [{ "log": "REJECT a: sent back to step 1/3 one" }]
}
```

| Key | Meaning |
|---|---|
| `config` | Settings that differ from the defaults. Can be missing. `places` says for a resource how many goals can hold it at the same time: `{"suite": 2}`. Without that, it is one. `goal_state` is the directory for the files of a goal, with `{{id}}` for its ID. The notes of gates show it for `{{state}}` |
| `now` | The time, in seconds since 1970 |
| `queue` | `queue.json` before the event |
| `change` | For each goal that changes: `set` has the whole new value of a key, `unset` the keys that are gone |
| `added`, `removed` | Whole goals that were added at the end, and the IDs of those that were removed |
| `order` | The IDs of all goals afterwards, if they are in another order. Without it the order has to stay |
| `top` | The whole new value of each key beside `goals` that changes. `remove` keeps the approvals by conditions and followers there, in `opened`, with the ID and the `repo` of the goal |
| `top_unset` | The keys beside `goals` that are gone afterwards |
| `do` | What has to be done after the queue was written, in this order |
| `moves` | What `history.jsonl` gets, in this order. Cases that do not name it say nothing about it. See [below](#timesjson) |
| `own` | Whether the event is a command, so that whoever gave it has read what went into the log. Cases that do not name it say nothing about it |
| `refuse` | In place of the keys above, from `change` on: the event is refused, and the queue stays as it is |

Everything that is not named stays the same. So a case without `change` expects an unchanged queue.

This is not JSON Merge Patch, where `null` removes a key. In the queue, `null` and a missing key can mean different things:
an errand that is being sent has `"sent_at": null`.

Numbers are equal if their values are (`1` and `1.0`). The order of the keys in an object does not count.

## Events

An event is an object with `type`. `src/event.rs` in the crate describes the fields of each one.

Some events answer something that took time, such as a launch or a check, or are commands that look something up first (`approve`, `accept`, `tell`, `remove`). `cleaned`, `keep` and `retire`, which belong to cleaning up, do too, and `clean` if no person asked for it. They carry `seen`, which describes the goal at the time when that began:

```json
["running", "t1", null, null, null, false]
```

These are `status`, `token`, `step`, `marked_by_human_at`, `workdir`, and whether the goal has an errand. `null` stands for a missing key.
If one of them differs now, the answer is `stale`. There are two exceptions: `workdir` counts only if the first value is `done`, and `accept` for a goal that
was not parked in the first place is `no`.
A case gives `seen` only if it is about an old answer. Otherwise the test fills in the values of the goal in `queue`. `"seen": null` stands for an event without it.

`check_answered` and `check_over` carry no `seen`, because a check can outlast what happens to its goal. They carry `run`, the name that the caller gave the check in
`start_check`. If the goal has no running `check_run` with that name, the answer is `stale`. If the record has `cancelled`, or a `token` that is not the one of the goal,
the record goes away, and the log says so. Nothing else happens.

`launch_failed` says with `may_pass` whether the same start can work in a moment. Then the goal stays as it is and gets `failed_start`, with the `token` that it had, `why`, and `again_at`, when `start` launches it again. That takes `again_at` away, and the next failure is the last one. As long as `again_at` is there, nobody is at the launch. `launch.json` has the cases about it.

`urgent` carries no `seen` either, because it is about no state of the goal. `urgent.json` has the cases about it, and about the order and the limit with such a goal.

`pause` carries no `seen` either, only `on`, and from `inbox` a `stop` like a verdict. It writes `paused` with `at` and the `gate_since` of the stop, and ending it adds `ended_at`. A record counts only for the stop that it names. While a goal is paused, no watcher is due, an answer of a watcher that was running is `stale`, the follower is not asked about it, and only a person can ask its worker something. `pause.json` has the cases about it.

`focus` is about no goal. It carries `themes`, the names of those whose goals go first, and the key `focus` of the queue keeps them. `themes.json` has the cases about it, and about the key `theme` of a goal. How the line looks with a focus is in `views.json`.

`change` carries no `seen`, because a person does not answer anything with it. Whoever gets the lock first wins. `change.json` has the cases about it.

`slept` is about no goal. It says for how many seconds the machine was asleep, and the key `slept` of the queue keeps that. Every limit for a worker or a check leaves that time out,
and those for a person do not. `sleep.json` has the cases about it.

`disk` is about no goal either. It says in `rooms` how many bytes are `free` on each disk, which is named by a `path` on it. One is missing if nobody knows. If one has less than `min_free` of `config`, the key `disk` of the queue gets `path`, `limit`, `since` and `told_at`, and no goal starts that is `pending`, until that disk has a fifth more than the limit. If only `told_at` is there, goals start, and it says when a person was last told. `disk.json` has the cases about it.

When `background` is true, `record.finished` can give the declaration in the last finished reply
in the same form as `screen`. Without it, a worker that still looks busy cannot finish on the
strength of a screen declaration while a command runs in the background.

A `record` can say in `said` what the model has said last: `{"answer": {"at": 1}}`, or `{"limit": {"at": 1, "until": 2}}` if it has reached a usage limit. `until` is missing if the agent does not say when that ends. The goal then gets the key `usage_limit` and waits. `limit.json` has the cases about it. `agent` of `config` stands for the program with its arguments. Only goals with the same one, the same `agent_kind` and the same `agent_args` share a limit. A goal without `agent_kind` has `agent_kind` of `config`.

`follow` and `followed` are about no goal either. `follow` asks the follower (`ask_follower`) if `follows` of `config` is set, a goal is at a gate whose conditions have answered and after which no step may push, and the key `follow` of the queue has no `at` that is `watch_secs` old. It writes `at` first. `followed` carries the goals that were `asked`, each with the `since` of its stop, the answer in `goals`, the goals whose worker is `gone`, or why the follower is `broken`. An entry counts only if its goal is still at that stop, and goes into `next_move` of the goal. With `follow_approves` of `config`, an entry with `over` opens the gate if its `commit` is the one that `tips` has for the goal, where its branch is now. `name` is the follower, for the record. If something speaks against it, `next_move` has the reason in `held`, and an entry without its goal in `tips` is skipped. The first answer at a stop tells nobody, and so does one during an errand. The optional `sample` of `followed` gives elapsed and sleeping milliseconds since boot in `total` and `sleep`. A timeout also sets `timed_out`. A missing answer after sleep can set `next_move.retry` to true. The reservation changes it to false and marks `follow.retry_only` for an early batch. A synthetic null records in `failed` whether it was retried. `follow.json` has the cases about it.

A verdict from outside has `stop`, with the `gate` and the `since` (the `gate_since` of the stop) that it is for. If `stop` also has `commit`, the verdict counts only
if the `commit` of the event, where the branch is now, is the same. An event without one is refused then. `verdicts.json` has the cases about it.

A gate with `needs_review`, or with that of `config` each gate at which a person looks at a change, opens only after a finished review. There, `approve` needs `reviews`, except after a merge and for a verdict of another program with its source and commit: `change` (`some`, `no_base` if nobody knows what to compare with, `nothing`, or `silent` if git does not answer), `has_tool`, the last finished review of the `whole`, and those of the `parts` of a split goal, each with the `commit` at which it is now. `parts_show_all` says whether everything on the branch of the goal is in the parts too, and `base` of a review what it was compared with, if that is not the usual commit. Nobody has to judge them before. `without_review` is the way around it, and only a person can use that. `reviews.json` has the cases about it.

A gate with `only_if_asked` is there for the questions of the worker before it. Only in front of such a gate, `observed` and `accept` need the fact `asks`: `card` if there is a card with questions, `nothing` if the worker has said that nothing is open, and `unsaid` if it has said neither. Only with `nothing`, the goal goes past the gate, unless it has `ask_person`. The gate then counts as reached, and nobody has approved anything. If the step has checks, `nothing_open` in `check_run` has the name of the gate until the last one has answered. `check_answered` then needs `asks` again, because the worker can have asked something meanwhile. A card and a statement also count while the goal is parked at the step. `gates.json`, `checks.json` and `park.json` have the cases about it.

`conditions_answered` carries no `seen` either. It carries `gate`, `since` (the `gate_since` of the stop) and `sender`. If the record in `conditions` is not the one of that stop and
that sender, or is not `asking` any more, the answer is `stale`.

## `conditions.json`

This file is about the programs that can open a gate in the place of a person: `approve_if` of a gate. The goal has a record of them in `conditions` for as long as it is at the gate.
`gate` and `since` say for which stop it is. With any other values, it does not count.

| `state` | Meaning |
|---|---|
| `due` | The next round asks them. Nobody has been told of the stop yet |
| `asking` | They are being asked about `commit`, by the process `sender` |
| `person` | The gate is up to a person, and `why` says why. `name` is the condition that did not agree, if it was one |

There is no way back from `person`.

A gate with `look` is always up to a person. `park.json` has the cases about that key: what a check with the answer `person` has asked about, and how a goal that nobody looks at goes back to its gate.

## `times.json`

This file is about the record of times, the key `times` of a goal. Nearly every event that moves a goal changes it, so the cases in all other files
leave it out: there, the test removes `times` from the goals before it compares them.

In the record, `steps` has the sums up to `at`, and `step` and `state` say what has been counted since then. Both are missing if nothing is being counted.
`partial` is `true` if a part of the time is not known. `visits` says how often the goal came to the step.

Most cases also have `moves`, one entry for each goal that has come to another step or state, or whose check has asked for a fix. `Move` in `src/times.rs` of the crate describes the keys
and the events. `was` is the step and the state before, and `since` when that began. `state` is `null`, and `was` too, if the goal is not under way.

## `usage.json`

This file is about the record of requests, the key `usage` of a goal. Each new `token` adds an entry, so the cases in all other files leave this key out too.

In an entry, `step` is the step that the request was for, or the gate if it was an errand. `arrived` is `true` once that is known. `used` has the tokens by model. It is `null` if they are unknown, and missing until `counted` has stored them. `partial` is `true` if requests are missing. `blurred` is `true` if one is missing right after this entry: what the agent says about it can then include the work of that one, so it is unknown.

In the event `counted`, `answers` has what the caller knows about each request: `{"used": {...}}`, `"not_there"` if the agent has records without this request, or `"unknown"`.

## `new-worker.json`

This file is about an errand of a goal at a gate whose worker is gone, with `errand_new_worker` in `config`. The goal stays at its gate while the worker starts.
Then `launched_at` of its `errand` is `null`. It is the time at which the worker was there afterwards, and missing in an errand that needed no new one.
`new_worker` is on the goal until a request has arrived there, and stays in the entry of `errands`.

## `card-errands.json`

This file is about the card that the worker of a parked goal or one at a gate writes because somebody has asked for it. `ask_card` puts `card_wish` on the goal, with the time in `at`, and `again` if a card about older work is to be replaced too.
Rounds say `write_card` for such a goal, with `has_card` if nobody needs one any more, and `unknown` with the reason if nobody can tell. If the worker is free, the wish becomes an errand with `"kind": "card"`. Its `commit` is where the branch was then.
`tried_at` of a wish is when a round could first not reach the worker. `card_failed` says when and why there will be no card, until somebody asks again or the goal leaves the gate. If an errand has failed, its `commit` is there too, until a round has said with `card_left` where the branch is now.
A wish that waits for room, or for another errand, loses its `tried_at`.

## `questions.json`

This file is about a question to the worker of a goal at a gate. `ask_worker` puts `question_wish` on the goal, with the `text` and the time in `at`. With a `stop`, it comes from `inbox` and counts only there.
Rounds say `put_question` for such a goal. The wish becomes an errand with `"kind": "question"`, whose `text` is the question. All else is as with the card: `tried_at`, `commit`, and `question_failed`, which also has the `text`.
`card_left` is for both. Its `kind` says which of the two failures is meant, and without it, it is the one of the card. A question goes before a card that is wished for at the same time.

## Refusals

| `kind` | Meaning | Also given |
|---|---|---|
| `no` | Not allowed | `text`, which people see |
| `damaged` | A key of a goal has a value of the wrong type, or two goals have the same ID. An answer about something that has happened has to be kept until that is repaired | `text` |
| `wait` | Not now. The verdict has to be tried again later | `text` |
| `stale` | The goal has moved on | `text` in some cases |
| `need` | A fact is missing. The caller has to find it out and ask again | `fact`: `worker`, `record`, `screen`, `unmet`, `commands`, `commit`, `head`, `uncommitted`, `dir`, `asks`, `arrival`, or `{"check": 1}` for the second check |

## `states.json`

This file is about what is refused or ignored in which state. `goals` has one goal per state. Each entry of `cases` has an event without `goal`,
the `states` in which to try it, and what is expected, which is the same for all of them.

The test also checks that each event about a goal has a case for each state, in any of the files. Each command also needs one for a check that is queued, running, put off (`later`) and cancelled.

## `views.json`

`inbox_actions` gives the queue prerequisites by goal as two booleans, first for a diagnostic and then for opening the gate. The caller also verifies the card, pipeline, executable and live review evidence.

This file is about what a queue means without an event, for the parts that no event shows. Each case has `name`, `config`, `now` and `queue` as above,
and at least one of these:

| Key | Meaning |
|---|---|
| `duty` | For each goal named: what its current request demands of the worker. `push` and `any_branch` say what the worker may do. `name` is the step, or the gate during an errand. `timeout_min` is `null` if the default setting applies |
| `may_stray` | For each goal named: may its worktree be on another branch than that of the goal by now? |
| `tidy_next` | For each goal named: what cleaning up has to do next. `worktree` and `entry` are what may go, `nothing` is for goals that it leaves alone, `adopted` for work that was taken over. An object says why not now: `later` with the reason, or `needed` with the goals that name this one in `after` |
| `branch_use` | For each goal named: which other goal uses its branch, `unfinished` or `done` |
| `approved_at_the_end` | For each goal named: was the approval of a person its end, with nothing after it? |
| `merged_commit` | For each goal named: the commit that a follower has found to be merged, if that has opened a gate since the last `reset`, or `null` |
| `may_have_pushed` | For each goal named: was a step that it got to allowed to push? |
| `kept_for_now` | For each goal named: was cleaning up tried too short a time ago to try it again? |
| `watch_order` | The goals whose watchers are due, in the order in which to look at them |
| `claimable` | The goals that can start or resume as far as resources go, in the order of the line. This does not count slots |
| `waits_for` | For each goal named that has not started or waits for its turn: what it waits for, as `list` shows it. Empty if the next round starts it |
| `waits` | For each goal named: the same as objects, as `pefleet state` prints them. `waits_for` has a text only once, for example if a goal waits behind the same one for two resources |
| `for_person` | For each goal named: what only a person can do. `why` is `dialog`, `gate`, `park`, `ready` (parked, but it meets its conditions by now), `watch` (a watcher has a note at a done goal) or `check` (a check does not end). `since` is a time, or `null` if nobody knows it. `gate` has the `name`, `since` and `quick` (does it need only a quick decision?) of the gate at which the goal waits, also while its worker is at a dialog during an errand. `errand` is `card` or `repair` if the worker is on one, and then the person can do nothing before its end, except for a dialog. These two are `null` if there is none, and the whole is `null` if the goal needs nobody |
| `turn` | For each goal named that is at a gate: who has the next move, if `follows` of `config` is set: `person`, `merge`, `others`, `worker`, or `unknown` before the first answer of the follower. Otherwise `null` |
| `waits_elsewhere` | For each goal named: `others` or `worker` if `turn` says so and nothing else needs a person, such as the note of a watcher. `worker` also needs an errand, or a chance of one: not more than three times `watch_secs` have passed since the move, the last errand, or the last look at an errand that waits. Otherwise `null` |
| `gate_note` | For each goal named: what there is to say to the person at its gate. First what somebody has noted who took the work over, if it is about this stop, then the `note` of the step with its placeholders replaced |
| `holds_up` | For each goal named: the others that cannot go on before it does, also because of goals in between. In the order of the queue |
| `order` | The goals that wait for their turn, the next one first, without those that need something that only a person can free. Others have to come first for some of them, or a slot is missing |
| `themes` | The themes that the focus or a goal names, with what their open goals are doing: those in focus first, with their `place` there, and those without a theme last. |
| `bottleneck` | What most goals in line wait for in the end, as `pefleet state` prints it, or `null` |
| `next_check` | The goal whose check begins next, or `null` |
| `times` | For each goal named: where its time went up to `now`, as `pefleet times --json` prints it. [docs/REPORTS.md](../docs/REPORTS.md#where-the-time-goes) explains the keys |
| `usage` | For each goal named: with these `answers` about its requests, is its record `complete`, and what have its `steps` used? `null` stands for unknown |
| `openings` | The gates that have opened without a person, the newest last: the goal, the gate, the time, and the status that the goal has now, or `null` if it has been removed |
| `outlook` | What the daemon goes by at the end of a round: `busy` counts what gets on without a person, including a check that still runs for a goal that is done, a gate whose conditions have not answered yet, and a parked goal that goes back to its gate if nobody looks, `waiting_for_a_person` the other goals at a gate and the parked ones, and `summary` is for the log. Done goals that are still watched are not counted, although the daemon goes on for them too. The caller has to look for those itself |

## `problems.json`

This file is about what is wrong with a queue. Each case has `name`, `queue` and `problems`. The goals have only the keys that the case is about.

| Key | Meaning |
|---|---|
| `problems` | The lines that `check` prints, in this order. As long as there are any, no round runs and no goal is added. `null` if the queue is too far from what is expected to look for them |
| `branch_clashes` | The lines about goals that would work on the same branch. Only `add` and `check` report these |
| `unknown_keys` | The keys in the steps of the first goal that nothing reads. `add`, `adopt` and `change` refuse a file with such keys. For a goal in the queue, `check` only gives a hint, and the rounds go on |
| `unreadable` | Why most commands refuse the queue, whether or not `check` finds problems: the `version` is not 1, a key has a value of the wrong type, or something in the array is no goal at all. This is the text of the kernel. The executable puts "cannot read queue.json: " before it if it does not begin with that. A case without it expects that they accept the queue, if its `problems` are empty |

## `insights.json`

A `park` move can carry `park_reason_code`. The optional `observation` of `check_answered` can refine a check asking for a person only when that answer causes the stop. Moves marked `park_continues: true` keep the same stop open and add no stop. Each new park in the half-open period contributes to `park_reasons` even if its code is unknown. The `park_stops` comparison gives stops and the distinct goal counts for the reason.

This file is about what follows from `history.jsonl`. Each case has a `name`, the `lines` of the history, and one or more of `looks` for a period, `compares` for two periods, `recap` for current needs and changes, and `retro` for a review with an empty current queue. Each entry of `retro` gives the signal, zero-based step index and occurrence count in report order.

A case may also have a `recap` with inclusive `from` and `to`, a queue of `goals` at `as_of` and the IDs with pending verdicts in `answered`. Compare `gap` and the ordered rows in `expect`, each with ID, group, last event and completion time. Missing values are null.

A line is an object as in the file, or short: `[100, "a", "launch", "one", "starting"]` has `at`, `goal`, `event`, `step` and `state`. A sixth entry is an object with other keys, such as `commit` or `ready`.
`index`, `of`, `gate` and `resources` come from the `steps` of the case, and `was` and `since` from the line before about this goal, unless the sixth entry has them. What is nowhere is `null`.

A case can have `cards`, those of the queue as they are at the end, and `cards_since`, if cards that were closed before that time may be missing. A card has a `name`, which is also its goal unless `question` is `true`, and the times `asked` and `closed`. `gate` is the step at which its goal was, and without it the goal was parked. `since` is when it came there. A card from the step before the gate has `after` instead, which is when that step began. `with` is the goal with which a question ends. `answers` has `[at, taken_at]` for each answer.

| Key of a look | Meaning |
|---|---|
| `from`, `to` | The period |
| `config` | As above |
| `goals` | The goals in the queue as it is now. One without `steps` has those of the case. Can be missing |
| `as_of` | When the queue was read. What the history says after that is right, and not the queue. If it is missing, that is all of the history |
| `expect` | What `pefleet insights --json` prints. Keys that are not named here are not compared, but an array has to have all of its entries |
| `causes` | The causes that are worth a line of their own, and the seconds of all others |

| Key of a comparison | Meaning |
|---|---|
| `before`, `after` | The two periods, each as `[from, to]` |
| `config`, `goals`, `as_of` | As for a look |
| `expect` | What `pefleet insights --compare-since TIME --json` prints, compared like that of a look |
| `has` | Some of the `numbers`. The others are not compared |
| `lacks` | What none of the `numbers` is like, as in `{"what": "fixes"}` |

## `issues.json`

This file is about whose text may become a goal. `issue` is an issue as a [tracker](../docs/ISSUES.md#another-tracker) reports it, and `cases` has what differs:

| Key of a case | Meaning |
|---|---|
| `people` | The IDs of those whose texts and whose acceptance count |
| `issue` | The keys that the issue has instead of those at the top. Can be missing |
| `accepted` | The issue may be used, because the person with this name has accepted it |
| `written` | It may be used, because only people on the list have written it. This is the name of the author |
| `refuse` | It may not be used, and why |

That an issue is taken only once is in `goals.json`.

## `cards.json`

This file is about the cards that say what a person has to decide. `text` is what an author writes, and `added` what pefleet adds to it. The cases have what differs, and `null` takes a key away:

| List | Its cases |
|---|---|
| `login_pages` | Whether a literal URL is safe to probe. No connection is made |
| `texts` | Whether a text is taken. `refuse` is how each line of the refusal begins, and is empty if there is none. With `goal`, the card is about a goal, which has stopped at `stop` |
| `fits` | Optional `taken_here` checks whether the latest reply was taken at this park. Whether a card is still about its `goal`, with the commit of its branch in `tip` and the fingerprint of its `files`. If one of these two is missing, nobody knows it at that moment. `fit` is `now`, `changed` or `over`. A stop with `after` is one that the goal had not reached when its worker wrote the card: `after` is the `step_started_at` of the step before the gate. If the card is a question `with` a goal, `goal` is that one, and only says whether the question is over. `end` is how the goal of the card has ended: `done`, or `left` if it is not in the queue any more. Without it, the goal has not ended, or the card belongs to none |
| `answers` | Whether a person can give this `answer` to a `card`. `refuse` is how the refusal begins, and is missing if there is none |
| `ranks` | What goes first. `holds_up` says that others wait for the goal. Without a `goal`, the case is about a `card` |
| `asks` | What follows for a gate with `only_if_asked` from the file where the card would be. `card` says what differs from the card at the top, and `kept` has what is there instead of one |

## `pipelines.json`

How a pipeline of a person is put together with the shipped pipeline that it names as its `base`. `base` at the top has the steps of that base, and each case has the content of the person's file in `file`. Then either `refused` has the lines of the refusal, or the case says what comes out:

| Key | Meaning |
|---|---|
| `steps` | For each step of the base that changes, by name, its keys with their new values. `null` means that the key is gone. Steps that are not named are as in the base, and an inserted step is as in `file` |
| `parts` | Each step of the result: its name alone if it comes from the base unchanged, `name: what changed; ...` if it was changed, and `name: after STEP` if it was inserted |
| `left_out` | What the file adds that the base has already |

## Do the cases notice a broken rule?

[cargo-mutants](https://mutants.rs) breaks the rules in many small ways and runs the tests each time. A change that no test notices is reported as `MISSED`.
After changing a rule, run it for the lines that you touched:

```bash
cargo install --locked cargo-mutants    # once

git add -N crates                       # so that the diff has new files too
git diff --merge-base main > /tmp/change.diff
cargo mutants --in-diff /tmp/change.diff -o /tmp
```

This takes a few seconds for each mutant. The results are also in `/tmp/mutants.out`. `No mutants to filter` means that nothing was tested,
because the change is not in the files that `.cargo/mutants.toml` names. For each `MISSED` one, ask whether a user would notice the difference.
If so, add a case here, and take what it expects from the documentation and not from what the kernel does. If not, leave it.

`.cargo/mutants.toml` also says what is left out and why. There is no need to run everything regularly. `cargo mutants -j 4 -o /tmp` does that, in a bit more than ten minutes.
