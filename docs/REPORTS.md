# Times, tokens and reports

## Where the time goes

`times` shows how long each goal has spent working and waiting. With an ID, it shows the steps of that goal:

```text
$ pefleet times
GOAL    WORKING  WAITING  PARKED  GATE   ERRANDS  NOTE
search  1h48m    5m12s    -       3h12m  6m40s    now at impl: working
tags    22m05s   -        41m10s  -      -        now at main: parked; incomplete, recorded since 2026-12-13 14:02:10
export  -        -        -       -      -        not started

$ pefleet times search
STEP           VISITS  WORKING  WAITING  PARKED  GATE   ERRANDS  NOTE
design         2       43m10s   5m12s    -       -      -        -
design-review  2       -        -        -       3h12m  6m40s    -
impl           1       1h05m    -        -       -      -        now: working
total          -       1h48m    5m12s    -       3h12m  6m40s    -
```

| Column | Meaning |
|---|---|
| VISITS | How often the goal came to the step. After a rejection, the time of the new visit is added to that of the earlier ones |
| WORKING | The worker had the step. This includes the launch, the setup and the checks |
| WAITING | The goal waited for a slot or a resource before a step |
| PARKED, GATE | It waited for a person |
| ERRANDS | The worker was on an [errand](EXTENSIONS.md#watching-goals-that-wait). This time is not part of GATE. An errand of a done goal counts for the last gate it passed |

- Time passes by the clock, also while no daemon is running. The end of a step counts from the round that notices it, and a parked goal counts as parked even if its worker goes on.
- The time before the first start does not count, nor does the time after `reset` until the next start. What was recorded before a `reset` stays. `continue` has the same effect as `reset` if the goal is at its first step and its worker is gone.
- A goal without steps has one step called `main`.
- pefleet does not guess. `incomplete` means that a part of the time is missing: the goal was under way before pefleet recorded times, it was taken over with `adopt`, or an older pefleet or an edit of `queue.json` has moved it since. Setting the clock back can have the same effect. `not recorded` means that nothing is known.

For other programs, `times --json` and `times <id> --json` print one JSON object per line and goal, always with the steps. This one is shortened to its first step:

```json
{"goal":"search","status":"running","as_of":1797163900,"since":1797150000,"complete":true,"now":{"step":"impl","state":"working","since":1797160000},"steps":[{"step":"design","visits":2,"working":2590,"starting":45,"waiting":312,"parked":0,"gate":0,"errand":0}]}
```

| Key | Meaning |
|---|---|
| `goal`, `status` | The ID, and the [status](CONCEPTS.md#goal-status) |
| `as_of` | The time at which the numbers are right, in seconds since 1970 like all times here |
| `since` | When the record begins. `null` if nothing was recorded, or nothing is known |
| `complete` | `false` if a part of the time is missing. The numbers are then what is known, and the real ones can be higher |
| `now` | What is being counted: `step`, `state` (`starting`, `working`, `waiting`, `parked`, `gate` or `errand`) and `since`, from when it is being counted, which is `null` if unknown. `now` itself is `null` if nothing is being counted, because the goal has not started or is done |
| `steps` | The steps that the goal has come to, in its order. All durations are in seconds and include the time up to `as_of` |
| `step`, `visits` | The name of the step, and how often the goal came to it |
| `working` | As WORKING above |
| `starting` | The part of `working` before the request had arrived, with the setup |
| `waiting`, `parked`, `gate`, `errand` | As the columns above |

`working`, `waiting`, `parked`, `gate` and `errand` add up to all the time that was recorded. These keys keep their meaning. Later versions can add keys, and values of `state`, so ignore what you do not know. Read this and not `times` in `queue.json`, whose form can change.

`.pefleet/history.jsonl` keeps the past itself: a line whenever a goal comes to another step or state, a check asks for a fix, or a daemon starts or ends. It also knows goals that you have removed. [`pefleet state`](#the-whole-queue-for-other-programs) shows it. Later versions can add keys and events. There are no prompts or other texts in it. pefleet never shortens it. With about 300 moves a day, it grows by about 25 MB a year. You can delete it at any time, and lose only the past.

## The queue on the whole screen

`pefleet top` shows how the queue is: who works on what, what needs you, who waits for whom, and how it came to that. It looks again each second, whether or not a daemon runs. It only looks: it changes nothing, takes no lock and asks no terminal.

**It also shows what the workers run.** Such a command can contain a secret, so use `--no-text` if others can see your screen. Reasons and notes stay, and they can quote a worker or the output of a command.

- **The graph at the top** shows how many records the workers wrote, with the newest on the right. The height of a column is their number in the minute before it, and the number at the top left is the end of the scale. An orange `▴` below it is a goal that got done at that time.
- **LINE** has a column for each step and a mark for each goal. `BOTTLENECK` names a resource that most of the waiting goals wait for.
- **NEEDS YOU** has the goals that cannot go on without you. For a worker [at a dialog](OPERATING.md#a-worker-at-a-dialog), which has a `?`, answer in its terminal.
- **TRACE** has a line for each goal, up to the last 3 hours. For longer spans, **FLOW** shows how many goals were in which state. A dotted line means that nothing is known about this time.

On a terminal with less than 110 columns or 38 lines, there is a **small view** with words instead of curves: what needs you, who is at work, who waits for what, and what comes next. The marks after a name are the steps of the goal: `●` is over, `◐` is where the worker is, `○` comes later or waits for its turn, `◆` is a gate that needs you and `◇` a later one, `?` is a worker at a dialog, and `!` is parked. If there is not enough room, names become a number such as `+3`. The terminal needs at least 40 columns and 8 lines.

**To see more of a goal,** select it and press enter: why it needs you, what it waits for and what it holds up, how long it was at each step, what you can type to let it go on, how to see its worker, and the command that shows its changes. `top` runs none of these commands. One that needs several lines has a `\` at their ends, so that a shell takes it as one. A `+3` opens the same way, and shows that part alone.

| Key | What it does |
|---|---|
| `↑`, `↓` | Select a goal, or a `+3` |
| enter, esc | Open what is selected, and go back |
| `?` | Show the keys, and what the marks mean |
| `t`, `T` | Show a longer or a shorter time: 1, 3, 12 or 24 hours, or 7 days. Only the large view shows it |
| `m` | Stop what moves only for decoration, or start it again. `--still` begins without it |
| Ctrl-L | Draw everything again |
| `q`, Ctrl-C | Quit |

If the queue cannot be read, the view stays as it was for up to 3 seconds, because somebody may be writing the file. After that, NEEDS YOU says why, and the goals come back as soon as the queue can be read. If what is shown is more than 15 seconds old, for example because a disk does not answer, the first line says how old it is. `top` keeps the settings from its start, so start it again after you have changed `pefleet.conf`.

`pefleet top --from FILE` shows a file instead, with what [`pefleet state --work`](#the-whole-queue-for-other-programs) has printed, and reads it again each second. [`crates/pefleet/tests/texts/top.json`](../crates/pefleet/tests/texts/top.json) is an example. `t` cannot show more of the past than the file has.

**Colors:** if `COLORTERM` is `truecolor` or `24bit`, the terminal gets exact colors, otherwise the nearest of 256. With `NO_COLOR`, or if `TERM` is `linux`, there are only bold, dim and reversed characters. TRACE and FLOW then show a step by its first letter, and FLOW has `.` for waiting and `!` for parked.

**Characters:** some terminals give lines, blocks or marks two columns, for example when they are set up for Japanese. So `top` asks the terminal at its start, and takes others such as `+-|`, `*`, `o` and `!` in place of those. It takes them for everything if the terminal does not answer within 0.2 seconds, which can happen over a slow connection, if the locale (`LC_ALL`, `LC_CTYPE` or `LANG`) is not UTF-8, or with `--ascii`. In names and texts, only these same characters are replaced.

## The whole queue for other programs

`pefleet state` prints one JSON object on one line, for programs that show the queue:

```console
$ pefleet state | jq -c '.goals[] | {goal, status, waits_for}'
{"goal":"search","status":"running","waits_for":[]}
{"goal":"filter","status":"pending","waits_for":[{"kind":"resource","resource":"db","goals":["search"],"step":null}]}
```

- It changes nothing, takes no lock and asks no terminal, so you can call it every few seconds. But it reads the whole history and the transcripts of the workers that are at work, which takes longer if they are long.
- `--span` is how far back `trace` goes: `30m`, `3h` or `7d`. The default is `3h`.
- **`--work` adds what the workers use their tools for.** These texts can contain secrets, for example in a command. Without it, they are `null`. No prompts and no feedback are in there in any case. But as in `list`, there are the reasons for which goals are parked and the notes of watchers. Such a reason can quote a worker that asked for a decision, or the output of a command that failed. So do not publish the object without a look.
- If the queue cannot be read, `queue.problem` says why, `goals` is empty, and the exit code is 1. The message is also on the standard error.

All times are in seconds since 1970, and durations in seconds.

| Key | Meaning |
|---|---|
| `as_of` | The time at which all of this is right |
| `queue` | `name` of the project, `home` (the directory with the state) and `problem` |
| `daemon` | `pid`, `version` and `since` of the daemon, or `null` if none runs. The last two are `null` if the history does not know it |
| `slots` | `limit` is the `PEFLEET_MAX_PARALLEL` that the daemon goes by, or that of the settings if that is not known. `taken` can be higher, because of steps with `past_limit` and [urgent goals](CONCEPTS.md#who-goes-first). It is `null` if the queue cannot be read |
| `resources` | Each resource with its `name` and the goals in `held_by`, which is empty if nobody has it. With several [places](CONCEPTS.md#several-places), it can be free although somebody is in there |
| `order` | The goals that wait for their turn, the next one first. See [Who goes first](CONCEPTS.md#who-goes-first). Goals that need something that only a person can free are not in it. Those behind a worker at a dialog are, because it can go on by itself |
| `bottleneck` | What most goals in line wait for in the end, or `null`. See below |
| `goals` | The goals, see below |
| `pulse` | How busy the workers are: `counts` has the number of records that they wrote in each part of the last hour. A part has `every` seconds and begins at a multiple of that, so the last one is not over yet |
| `quiet_from` | After so many seconds of silence, a worker is worth a look. It is half of `PEFLEET_STALL_SECS`, and `null` if that is 0 |
| `history_since` | When the [history](#where-the-time-goes) begins, or `null` |
| `span` | How many seconds `trace` goes back |
| `trace` | Where goals were, also removed ones: `goal`, `step` with its `index` from 0, `of` how many, whether it is a `gate`, its `resources`, `state` as `now` in `times`, `from` and `to`, which is `null` for the present |
| `done` | `goal` and `at` for everything that got done within `span`, and at least within the last 24 hours |
| `wire` | The last 100 events, oldest first: `at`, `goal`, `event`, `step`, `tool` and `text`. `event` is `tool` for a call by a worker in the last hour. For a goal that moves, it is `start`, `wait` (for its turn), `arrive` (at a gate), `park`, `errand`, `return` (from an errand), `approve` (also by the conditions of a gate), `reject`, `continue`, `accept`, `done`, `reset` or `remove`. `fix` is a check that asks for one |

A goal has these keys:

| Key | Meaning |
|---|---|
| `goal`, `status`, `step` | The ID, the [status](CONCEPTS.md#goal-status) and the name of the current step |
| `steps` | All steps, with `name`, `gate` and `resources` |
| `since` | Since when the goal has been in its present state, or `null` if that is not known or it is not under way |
| `done_at` | When it got done |
| `needs_person` | What only a person can do, or `null`, as while the [conditions](GATES.md#gates-that-open-by-themselves) of a gate are being asked. `why` is `gate`, `park`, `ready` (a parked goal that meets its conditions by now), `watch` (a watcher found something at a done goal), `dialog` (the worker is [at a dialog](OPERATING.md#a-worker-at-a-dialog) and has to be answered in its terminal, also during an errand) or `check` (a check whose answer nobody needs any more does not end, and keeps its resources). `since` can be `null`. `text` is what there is to know, `gate` the name of the gate, and `commit` the one that the goal had when it got there |
| `waits_for` | What a goal waits for that has not started or waits for its turn. `kind` is `after` (the goal in `goals` has to be done, or to come to `step`), `resource` (the `goals` hold it, and with several places one of them is enough), `turn` (it is free, but the one in `goals` goes first), `slot` or `check` (a check of the goal itself has to end). Empty if the next round starts the goal |
| `holds` | The resources that it holds |
| `holds_up` | The goals that cannot go on before this one does, also because of others in between. If it shares a resource with several places, another holder can let go of it first |
| `quiet`, `record_at` | How long the worker has been silent, as QUIET in `list`, and when it wrote its last record. `null` if it is not at work |
| `doing` | What the worker is doing, or `null` if it is not at work: the call of a tool that has not ended, with `open` as `true`, or else the last one since the request: `tool`, `at`, `open` and `text` |
| `busy_with` | `check` while a check runs for the goal, `errand` while its worker is on one, otherwise `null` |
| `activity` | The number of records that the worker wrote in each of the last 60 minutes of the clock, the present one included, or `null` if it is not at work |
| `times` | The keys `since`, `complete`, `now` and `steps` of [`times --json`](#where-the-time-goes) |
| `branch`, `worktree`, `target` | Where the work is and where it goes |
| `worker` | `name` and `terminal` of the worker, whether or not it still runs. `null` if there has been none or the goal is done. `look` is the command that shows the worker, or `null` if its terminal shows it by itself, as Herdr and Rex do |
| `commands` | What you can type as it is to let a goal go on that needs you: `approve` at a gate, `continue` for a parked goal unless another one has a resource that it needs, and `accept` before that if the goal meets its conditions by now. `[]` in all other cases, and for a parked goal also during a check. Rejecting also needs your feedback, so it is not here |
| `diff` | The program with its arguments that shows what the goal has changed, or `null` if there is no worktree or no branch that the work goes to |

There is a `bottleneck` if at least three goals wait for the same in the end, these are more than half of those in line, and three of them have waited for five minutes. For this, pefleet goes from each goal to the one that holds what it needs, and on to what that one waits for. `kind` is `resource` (a goal at work has the one in `name`), `person` (the goal in `name` needs one, or its worker is at a dialog) or `slot`. `goals` are those that wait, and `since` is when the third of them began to. Goals that come after others do not count, because that is how you planned it.

These keys keep their meaning, and all of them are always there, also if there is nothing to say. Later versions can add keys, and values of `kind`, `why`, `state`, `event` and `busy_with`, so ignore what you do not know. The wording of texts and the order of `goals` can change.

## Tokens

Programs control the work, and they use no tokens. With `--tokens`, `times` shows what the agents have used, next to the time of their work:

```text
$ pefleet times --tokens
GOAL    WORKING  ERRANDS  INPUT  CACHE-WRITE  CACHE-READ  OUTPUT  NOTE
search  1h48m    6m40s    430k   398k         6.4M        98.6k   now at impl: working; model-a, model-b
tags    22m05s   -        ?      ?            ?           ?       now at main: parked; tokens unknown
export  -        -        -      -            -           -       not started

$ pefleet times search --tokens
STEP           WORKING  ERRANDS  INPUT  CACHE-WRITE  CACHE-READ  OUTPUT  NOTE
design         43m10s   -        310k   150k         2.0M        61.5k   model-a, model-b
design-review  -        6m40s    12     18.0k        310k        4.1k    model-a
impl           1h05m    -        120k   230k         4.1M        33.0k   now: working; model-a, model-b
total          1h48m    6m40s    430k   398k         6.4M        98.6k   models added up, see --json
```

INPUT is new input, CACHE-WRITE is input that was written to the cache, and CACHE-READ is input that came from it. The kinds are never added up, because their prices differ a lot. So do the prices of models. A row adds up the models in NOTE, and `--json` has them apart.

**The numbers are a lower bound.** In a comparison on 2026-12-13, up to 19% of the output and 8% of the cache reads of the main model were missing, most in sessions that had been compacted, and a part of that is unexplained. They come from the transcript of Claude Code and count each answer in it, also those of subagents and of other models that were asked for advice. Not counted are, as far as known:

- what Claude Code does for itself and does not record, such as titles, summaries while you are away, and parts of the compaction of long sessions
- agents that the worker, a check or a watcher starts as a program of its own
- a new session that somebody starts in the place of the worker
- what a worker goes on doing after its goal is done, for example because you used `done` while it was busy

What belongs to which step:

- A step has everything from its request until the next request in the same session, also if the goal was parked or somebody talked to the worker at a gate. When the goal comes to the step again, this is added.
- A request that a watcher asks for belongs to the gate, like the time of the [errand](EXTENSIONS.md#watching-goals-that-wait).
- If the worker was replaced, the sessions of both count.

pefleet does not guess here either:

- `?` means unknown: the transcript is gone, cannot be read or is not understood, `PEFLEET_TRANSCRIPT` is `0`, or the agent is not Claude Code. A sum with an unknown part is unknown too.
- `tokens incomplete` means that requests are missing, for the same reasons as with the times. The numbers are those of the other requests. If it cannot be told what the request before a missing one has used, that is unknown. `tokens not recorded` means that there are none to show.

pefleet stores the numbers in the first round after a goal is done. They stay when Claude Code deletes the transcript, which it does after some weeks, and after `clean`. What is unknown then stays unknown. Until then, `times --tokens` reads the transcripts each time. `list`, and `times` without `--tokens`, do not count anything.

With `--json`, each object has `tokens_complete` in addition, and each step has `tokens`, here shortened:

```json
{"goal":"search","tokens_complete":true,"steps":[{"step":"design","tokens":{"model-a":{"input":40,"cache_write":150000,"cache_read":2000000,"output":31500},"model-b":{"input":310000,"cache_write":0,"cache_read":0,"output":30000}}}]}
```

| Key | Meaning |
|---|---|
| `tokens_complete` | `false` if requests are missing. The numbers are then those of the other requests |
| `tokens` | The tokens by model. `{}` if there was no request, or none is recorded and `tokens_complete` is `false`. `null` if they are unknown |
| `input`, `cache_write`, `cache_read`, `output` | As the columns above |
