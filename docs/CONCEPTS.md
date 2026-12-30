# How pefleet works

## How it works

A **goal** is a piece of work with a prompt. The [**daemon**](OPERATING.md#the-daemon) (`start`) repeats a **round** every 20 seconds. In each round it:

1. applies gate verdicts that arrived from outside,
2. checks the errands and the running goals: finished, waiting for an answer, timed out or stalled,
3. checks whether parked goals have met their completion conditions since, and sends those that nobody has looked at [back to their gate](PIPELINES.md#back-to-the-gate), if their step says so,
4. runs the checks of goals and errands whose other conditions are met. See [Checks](EXTENSIONS.md#checks),
5. asks the conditions of gates that goals have just reached. See [Gates that open by themselves](GATES.md#gates-that-open-by-themselves),
6. starts or resumes goals whose dependencies are met and whose resources are free, up to `PEFLEET_MAX_PARALLEL` at a time, and some beyond that. See [Who goes first](#who-goes-first),
7. runs the watchers of goals that wait, when it is time. See [Watching goals that wait](EXTENSIONS.md#watching-goals-that-wait).

To start a goal, pefleet creates its worktree, opens a **place** for it in the terminal (a Herdr workspace, a session of Rex or tmux, or a terminal in Orca), starts the agent there and sends the prompt. The agent in that place is the **worker** of the goal. In Herdr and Rex, pefleet can confirm delivery to Claude Code from a change in status or a new transcript entry with the request. If it sees neither after two attempts, it parks the goal. In tmux and Orca, Claude Code itself reports the prompt, and there is only one attempt. [How delivery is confirmed](PATTERN.md#confirming-that-a-prompt-arrived) depends on the agent and terminal.

### When a goal is complete

All of these must hold:

- The worker wrote the **declaration**, a line in an agreed format. It contains a **token** that changes with every request, so an old declaration does not count.
- The **artifacts** exist. These are the files you listed with `--artifact` or `done_when.artifacts`.
- The worktree is on the goal's branch and has no uncommitted changes.
- The **checks** of the step pass, if it has any. See [Checks](EXTENSIONS.md#checks).

If a worker declares completion too early, pefleet tells it once what is missing. The next time, the goal is parked.

### Goal status

| Status | Meaning |
|---|---|
| `pending` | Not started |
| `launching` | Being started, or being given a step |
| `running` | The worker is on it, or its result is being checked |
| `waiting` | Under way, and will resume when it is its turn and a slot and its resources are free |
| `gate` | Stopped at a gate, waiting for a person, or for a moment while its conditions are asked |
| `park` | Stopped because pefleet cannot go on by itself, waiting for a person |
| `done` | Complete |

`list` shows the status, the current step, how long the worker has been silent, and what the goal waits for:

```text
ID           STATUS   STEP        QUIET  WAITING-ON               NOTE
tags-schema  running  -           12s    -                        -
tags-api     pending  -           -      after:tags-schema        -
search       running  1/4 design  2m05s  -                        -
search-docs  pending  -           -      after:search@acceptance  -
```

WAITING-ON can show:

| Shown | Meaning |
|---|---|
| `after:ID`, `after:ID@STEP` | This goal or step has to come first |
| `res:NAME` | Another goal has this resource. If it has [several places](#several-places), all of them are taken |
| `turn:ID` | The resource is free, but this goal needs it and is ahead in line. If the resource has several places, goals ahead need all that are free, and this is the first of them. See [Who goes first](#who-goes-first) |
| `check` | A [check](EXTENSIONS.md#checks) of the goal itself has not ended yet |
| `slot` | Only a slot is missing |
| `disk` | [Little disk space](OPERATING.md#when-little-disk-space-is-left) is left, so no new goal starts |
| `usage-limit` | The agent has reached its [usage limit](OPERATING.md#when-the-agents-have-reached-their-usage-limit). The worker of this goal has met it, or a new one would |
| `(ready)` | The next round starts it, unless something changes before that |

For a goal at a gate, NOTE says how long ago it got there: `waiting for review for 3h12m`, or `waiting for a quick decision for 3h12m` if its pipeline [says so](PIPELINES.md#quick-decisions). This includes [errands](EXTENSIONS.md#watching-goals-that-wait). If the gate has [conditions](GATES.md#gates-that-open-by-themselves), it also says that they are being asked, or why they leave the gate to you. After an opening without you, it names the gate and the conditions.

## Dependencies and resources

```bash
pefleet add tags-schema "Write a migration that adds a tags table" \
  --resources db-schema --artifact notes/tags-schema.md
pefleet add tags-api "Implement the API for tags" --after tags-schema
```

**`after`** lists what must happen first. It has two forms:

| Form | Met when |
|---|---|
| `"<id>"` | That goal is done |
| `"<id>@<step>"` | That goal has reached that step, so every step before it is complete |

**`resources`** are names you make up, such as `db-schema`. Two goals that declare the same name never run at the same time, unless you give the resource [several places](#several-places).

### Starting at a reached step

With `--after search@acceptance`, a goal starts as soon as `search` arrives at its `acceptance` step. It does not wait for the review there. `search` has to be in the queue already.

- The new goal starts from the commit at which the other goal reached that step, even if that goal has moved on. To start from the final result, use the form with only the ID.
- If the other goal is rejected back to an earlier step, goals that have not started wait until it arrives again. Goals that have already started keep running, [with the rejected work in them](#when-the-other-goal-is-rejected).
- If you mark the other goal as `done` before it reaches the step, or before it reaches it again after a rejection, the new goal starts from the end of the other goal's branch.
- The step must exist and cannot be the first one. `add` refuses other values, and it refuses cycles.

The work you build on may still change. Use this form only where that is acceptable.

#### When the other goal is rejected

If you reject `search` after `search-docs` has started from it, `search-docs` goes on with what you have rejected. You hear of that twice:

- **At its gates,** `list` and the notification say `it started from work of search that was rejected later`. Wait with `approve` until `search` is done: the step `land` merges the new work.
- **If it gets to `land` before that,** `trunk/land` parks it. It names the rejected commits and the command that sends the goal back. `reject` with `--to impl` also frees the resources that `search` needs to get on. In a pipeline of your own, name the step that writes the code. `accept` puts the rejected commits on your branch.

If `search` never lands, or its worker has replaced the old commits instead of adding to them, the old commits stay in the branch of `search-docs`, and it is parked each time. Then send it back with the wish to revert them, look at the result, and use `accept`.

This is not said if you send `search` back only to a step after a gate that you had approved, because what `search-docs` started from is still approved then.

Goals that have started from `search-docs` meanwhile are treated in the same way.

### Who goes first

All goals that could go on stand in one line:

1. goals that you have [marked as urgent](#putting-a-goal-first),
2. goals whose next step has [`past_limit`](PIPELINES.md#steps-and-gates), such as `land` in the shipped pipelines,
3. other goals that are under way,
4. goals that have not started.

Within each group, the order is that of the queue. With [a focus](#themes-and-the-focus), goals of the themes in it come first in each group but the first one.

**No goal takes a resource that a goal ahead of it needs**, even if that one cannot start yet. So a resource can be idle for a while, but a goal that needs two resources gets its turn. This also holds for a running goal: if its next step needs something that a goal ahead is waiting for, it becomes `waiting` and lets that one pass. What a goal holds already, it keeps.

Some things are outside of this order:

- A goal that waits for something that another goal holds at a gate or parked is not in line. Nobody knows when that ends, so nobody keeps clear for it.
- `continue`, errands and a gate with `hold` that gets its resources back take what is free.
- A goal that has reserved its resources keeps them until it resumes, also if a landing or an urgent goal needs them.
- A new goal can be passed by goals that are under way. If you keep adding goals, one that needs a busy resource can wait for long. `list` shows `turn:` then.

### Several places

Some resources bear more than one goal at a time. If your machine can run all tests twice at the same moment, say so in `pefleet.conf`:

```bash
PEFLEET_PLACES="suite=2"    # for several: "suite=2 build=3". All others have one place
```

Then up to two goals hold `suite` at the same time, and the third one waits. A goal takes one place, however often it and its step name the resource.

**This is not for things that exist once**, such as a port, a database or a test account. Two goals with a place each would use the same one, and pefleet does not tell them apart. Use it only if each goal brings its own, or if the resource stands for the load on your machine. Before you set it for tests, run them in two worktrees at the same time.

- The order stays the same. Nobody takes the last place that a goal ahead needs. With `suite=2`, one goal can land while another one is in its step `suite`. Two never land together, because `land` still has one place. While a second one waits to land, it keeps the other place of `suite` free.
- If all places are held at gates, by parked goals or by checks that only you can end, goals that need one are not in line. As long as one place gets free without you, they are.
- **If you lower the number** or remove the setting while more goals than that hold the resource, nobody is interrupted: workers finish the step that they are in. After that, or when you continue a parked goal, a goal goes on with the resource only if fewer goals than the new number are at work with it. Otherwise it waits, and `continue` refuses. Goals without a place get none until fewer goals hold the resource than the new number.
- The setting is about your machine, so it is not part of a pipeline. Restart the daemon after a change. Commands use the new number at once, but the daemon goes on with the old one, so until then `list` can show something else than what happens.
- The request of the step `suite` says that no other goal runs all tests at the same time. With `suite=2`, copy `prompts/suite.md` from where pefleet is installed to `$PEFLEET_HOME/prompts/`, and say there that another goal may, so that no worker stops the tests of another one.

### Putting a goal first

```text
$ pefleet urgent search
search is urgent. It starts as soon as these are done: after:tags-api (not urgent)
```

An urgent goal is ahead of all others in line, with every step until it is done. The command says what the goal waits for, if anything. `list` shows `urgent` under NOTE. `pefleet urgent search --off` takes the mark back.

- **One urgent goal at a time goes beyond `PEFLEET_MAX_PARALLEL`.** You can mark more. While one of them is at work, the others need a free slot, and get the next one. A goal that has gone beyond the limit counts towards it, so no ordinary goal starts until there is room again.
- **Nobody is interrupted.** If another goal has a resource that the urgent one needs, the urgent one gets it next. A goal that has reserved the resource goes on first, and may have to wait for a slot itself.
- **Others keep clear of what an urgent goal needs, also while it waits for a slot.** If you mark a second goal that needs `suite`, approved goals cannot land until it has had its turn, and that can take as long as the first one works. Mark a second goal only if it is worth that.
- **`after` stays in force.** The goals that come first do not become urgent too. If it has to be fast, mark them as well.
- **The mark ends when the goal is done.** It survives `reset`, a gate, a rejection and a park. If you take it back while the goal runs, the goal is not interrupted, and keeps its slot like any other that is under way.
- **This is for you to decide.** No pipeline, check, watcher, verdict or rule of pefleet marks a goal. pefleet cannot tell an agent from a person, though. An agent that looks after the queue must use `urgent` only when its person asks for it, and a worker never. `pefleet.log` says when a goal was marked.

### Themes and the focus

If several goals belong together and have to come before others, give them a theme, and say which themes go first:

```text
$ pefleet add answer-cards "..." --theme inbox
Added answer-cards
inbox is a new theme. The others: docs
$ pefleet focus fixes,inbox
In focus: fixes, inbox
No open goal has the theme fixes
These go first now: answer-cards
$ pefleet focus
1. fixes  nothing open
2. inbox  1 open: 1 not started
Not in focus: docs (2 open), 4 open without a theme
```

**A theme** is a name on a goal, and nothing else. A goal has none or one. The name follows the rule for IDs: up to 29 lowercase letters, digits and hyphens, beginning with a letter. Nobody has to create it, and it exists as long as a goal or the focus names it. What the theme is about belongs into [an issue](ISSUES.md).

**The focus** is a list of themes, with the most important one first. Each `pefleet focus` with a list takes the place of the whole list, and `--off` takes it away. It also counts for goals that you add later, so you need not move each one.

- **The focus counts within a group** of [the order above](#who-goes-first). A new goal of a theme in focus starts before other new ones, but goals under way still go first. Goals with another theme or none come after those in focus, in the order of the queue.
- **`urgent` goes before every theme.** Among urgent goals, the focus does not count.
- **`--first` and `--ahead-of` do not go past the focus.** For a goal outside of it, `--first` means first among those outside, and the answer says so. If the goal has to come first all the same, give it a theme that is earlier in the focus, or use `urgent`.
- **`after` stays in force,** and what a goal waits for does not come into focus by itself. `focus` names such goals.
- **Nobody is interrupted, and no slot is kept free.** If no goal in focus can start, the next one in line does.
- **Goals outside can wait for long.** They keep clear of what a goal in focus needs, also if they are under way. That ends when you change the focus. `list` shows `turn:` then.
- **The focus stays until you change it,** also when no goal of its themes is open. Otherwise, the next one would have to wait.
- **This is for you to decide,** like `urgent`. An agent may give a theme to a goal that it adds, by what the goal is about. It changes the focus only when its person asks for it.

No goal moves in `queue.json`, so `--off` brings the order of the queue back. `list` shows the goals in the order of the queue, and `pefleet next` those that can start, in the order of the line. If somebody has edited the key `focus` in `queue.json` so that it cannot be read, the goals go on as without a focus, and `list` and `check` say so.

### How long resources are held

- A goal's `resources` are held while it runs. A step's `resources` are held only during that step.
- If another goal holds what the next step needs, or needs it too and is ahead in line, the goal becomes `waiting` and releases everything, including its own `resources`. This avoids deadlocks.
- At a gate, everything is released. A gate with `"hold": true` keeps the goal's resources and those of the work step before it.
- A goal can reach a gate with `hold` after it released its resources: when the step before is a gate without `hold`, or when you `accept` it with `PEFLEET_PARK_HOLDS=0`. It gets them back if all of them are free. If another goal has one of them, it stops at the gate without any, and the log, the notification and `list` say so. It does not get them later at that gate, except for an [errand](EXTENSIONS.md#watching-goals-that-wait). The next work step waits until what it needs is free.
- A goal that goes [back to its gate](PIPELINES.md#back-to-the-gate) gives up everything, also if the gate has `hold`.
- A parked goal keeps its resources, unless `PEFLEET_PARK_HOLDS=0`. With that setting, `continue` refuses while another goal has them, and so does `accept` if the step has checks.
- When you approve, reject or accept a goal that still holds resources, it reserves what its next step needs until it resumes. If another goal has part of that, or is ahead in line and needs a part that this goal does not hold yet, it releases everything and waits.
- `done` and `reset` free the resources at once, or at the end of a [check](EXTENSIONS.md#checks) that still runs, even if the worker is still busy, and so does `reject` with those that the earlier step does not need. pefleet cannot interrupt the worker, so another goal may then start and use the same resources. The command warns you about that right away, also if the worker is blocked, for example at a dialog. Stop the worker, or let it finish before another goal that needs them starts. There is no warning if the terminal does not answer.
