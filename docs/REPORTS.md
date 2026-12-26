# Times, tokens and reports

## Returning to a queue

If you come back after a night away, run `pefleet recap --since 8h`. An old review that still needs you comes first. If another goal passed review and finished while you were away, its line shows the result. The monitor may already have heard about both. You can repeat the report without taking events from [`wait`](OPERATING.md) or reading anybody’s answers.

- **Now** shows what needs you, then paused gates and work waiting on others, a worker or a pending verdict. Use the goal ID in `pefleet inbox` to find its card if it has one. Press `h` there for paused goals. Answer a dialog in the worker’s terminal. The queue can change while you read.
- **Changes** covers both endpoint seconds. Each goal has one line. If it appears above, its changes are on that line. The report keeps the last significant move, such as starting work, arriving at a gate, a request for a fix, a reset or removal, and shows the gate and completion when known. A goal marked done need not have merged. Look up the goal, event and time in `history.jsonl` in the queue directory, or open the saved `goal.json` when shown.
- **Incomplete history** means recording started late, records were damaged or moves appear to be missing. With no usable history, you still see current needs and dated completions in the queue. “No changes recorded” means no relevant change was found. Deleting the end of the file can leave no sign.

For a past shift try `pefleet recap --since "2026-12-13 08:00" --until "2026-12-13 16:00"`. Both times accept minutes, hours or days ago (`30m`, `8h`, `2d`) or local date and time with optional seconds. The end defaults to now and cannot go beyond it. Only changes are limited to that period. The decisions always refer to the current queue.

## Where the time goes

For a [proposal to finish without a PR](GATES.md#finishing-without-a-pull-request), look in the goal's `no_pr_decisions` in `queue.json` or its saved `goal.json`. Each decision keeps the reason and links. The shared history adds only `no_pr.revision` and `no_pr.decision` to the move. After deletion of both goal records, that history cannot recover the details.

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
| ERRANDS | The worker was on an [errand](EXTENSIONS.md#watching-goals-that-wait), also one for [a card](OPERATING.md#asking-the-worker-for-a-card) or [a question](GATES.md#asking-the-worker-something). This time is not part of GATE. An errand of a done goal counts for the last gate it passed |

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

`working`, `waiting`, `parked`, `gate` and `errand` add up to all the time that was recorded. These keys [keep their meaning](STABILITY.md), but not yet those of [`--tokens`](#tokens). Later versions can add keys, and values of `state`, so ignore what you do not know. Read this and not `times` in `queue.json`, whose form can change. Goals that have left the queue are not listed. Their record is in `goals/<goal ID>/goal.json`, whose form can change too.

`.pefleet/history.jsonl` keeps the past itself: a line whenever a goal comes to another step or state, a check asks for a fix, a [follower](OPERATING.md#who-has-the-next-move) says something else about a goal at a gate, or a daemon starts or ends. It also knows goals that you have removed. [`pefleet state`](#the-whole-queue-for-other-programs) shows it, and [`pefleet insights`](#finding-the-bottleneck) says what follows from it. Later versions can add keys and events. There are no prompts or other texts in it. pefleet never shortens it. With about 300 moves a day, it grows by about 25 MB a year. You can delete it at any time, and lose only the past.

## Reviewing finished work

Run `pefleet retro --follow` in a private terminal for one queue. It watches for new endings every five seconds until you press Ctrl-C. To look back once, run `pefleet retro`. No findings means no output on stdout. A warning or a failed read goes to stderr. A failure ends only the review.

A goal must have started and then reached `done` (including by hand), or been removed while under way. The queue must still confirm completion or absence respectively. Removing an already finished goal is cleanup. A reset starts over. Long waits and a single setback are common enough to skip.

| Twice in one goal at the same step | What to investigate |
|---|---|
| One check asked for fixes | Could a project prerequisite be checked before launch? |
| A gate sent work back | Did both revisions miss a condition that a regression test could cover? |
| Work was parked again after resuming | Can a stand-in reproduce a fault in recovery? An outage can look the same. |

Each suggestion gives the step number, counts, latest outcome and time, a possible remedy and a way to test it. These are leads. A comment can help explain a failure but grants no permission. Normal command startup still reads your configuration and can run project checks. The review itself reads queue state and history locally. It never consults sessions, comments or a model, files issues or edits policy. Reports omit names and free text. Anyone who sees your output can still learn when and how often work failed.

Only the latest lifetime of each ID in the last 1 MiB and 4,096 complete history lines counts. A missing start, broken sequence, quick cleanup, replacement or concurrent edit can hide a finding. If the file is replaced, shrinks or grows beyond the window between polls, follow skips that batch and resumes from its end. Same-size rewrites can go unnoticed. At most three findings appear per batch, newest first. Matching kinds at the same step name and position (and same check for fixes) share one finding, even across different pipelines. Follow remembers the last 256 printed keys in memory. Nothing is saved. A separate run can show the same finding again.

## Finding the bottleneck

`times` is about single goals. `insights` looks at a period and says what goals under way waited for, and who had it:

```text
$ pefleet insights --since "2026-12-13 20:28" --until "2026-12-13 21:57:46"
1h29m, 9 goals done after `land`, 5 after `await-review`

GOALS UNDER WAY WAITED FOR       TIME    GOALS
suite, while step suite used it  53m51s  11
suite, while step land used it   27m19s  8
a slot                           21m50s  6
other                            1m10s   -
total                            1h44m   14     under way in line: 1 at the start, 3 at the end

SLOTS   all taken 98% of the time (limit 4, 5, 6): impl 49%, design 39%, suite 6%, land 6%
READY   2 goals were ready to start at the end. Such goals waited about 1h21m in total with all slots taken
PERSON  1h18m at gates, 49m09s parked. Goals under way waited 26s for what parked goals held
        48m19s  search parked at impl
        18m58s  tags at the gate await-review, still there
        17m15s  export at the gate await-review
CARDS   6 written, 5 answered after 9m10s (median), 17m15s at most
        4 of these answers: a decision about the goal, such as an approval
        1 had no answer at the end: tags, for 16m20s
        1 answer read by an agent after 40s
        2 gates waited 21m05s without a card, 12m40s at most
        Gates with a card waited 8m30s until it was written

TRY
- Drop the step suite. land has all of its resources and checks, and suite has changed no commit in 10 of 10 runs.
  Then an error shows only in land, after the steps in between. Look whether a later request needs what suite writes.
- Set "past_limit": true for the step land. Goals waited 21m20s before it for nothing but a slot.
  Then one more goal can work at a time.

NOT NOW
- A higher PEFLEET_MAX_PARALLEL: goals under way already wait, and more of them would join the line.
```

`--since` and `--until` take a time ago (`30m`, `3h`, `7d`) or a local time, with or without seconds. Without them, it is about the last 24 hours. Choose a period in which you worked as usual: at night, the answer is nearly always a person. It changes nothing, takes no lock and asks no terminal.

- **The minutes of goals are added up.** If two goals wait for the same at once, they count twice.
- **A goal under way has started and is not done.** Those that have not started do not count in the table, nor in the numbers "in line" below it, because a long list of plans is no bottleneck. They have the line READY. So this does not show whom a goal at a gate held up that others come `after`.
- **A goal waits for the first of its resources that another goal had,** or that had no [place](CONCEPTS.md#several-places) left, and otherwise for a slot if all were taken. Causes that were too small for a line are in `other`, and so is the time until the next round, while a goal kept clear for one ahead of it, or while no daemon ran. A goal at a gate with `hold` counts as having no resources, so what waits for it is in `other` too. `--json` has all of them.
- **SLOTS** says what the workers were used for, and not what others waited for. The step with the most work is often not the one that holds things up.
- **READY** is about goals that had not started although those that they come `after` were done. Their waiting counts while all slots were taken, added up over the goals, also if a resource was missing as well. The history does not know their names, and if you add a goal or change its `after`, that counts only from the next move of any goal on. So the time is not exact. The line is missing if no such goal waited while all slots were taken, and none was left at the end.
- **PERSON** names the three places where a goal waited for a person longest, below the sums. Only the time in the period counts, and if the goal came to the same gate again, that is added. Only a quick decision and a later look at the same gate are two entries. `still there` means that it waits there now, whenever the period ended. A goal on an errand does not wait for a person in that time.
- **OTHERS** is there if a [follower](OPERATING.md#who-has-the-next-move) has said that others or the worker had the next move at a gate, with the three places where goals waited for that longest. That time is a part of the time at gates, and PERSON leaves it out. The history has what the follower said whenever that changed. Lines that an older pefleet wrote do not have it, so for a goal that waited there already, the queue says since when the follower has said what it says now. What `inbox` decides by itself is not in the history: there, a watcher that asks for you, or a worker that has got no errand for long, makes the gate yours sooner. Without a follower, the line is missing, and everything at gates is the time of the person.
- **PERSON** also says for how long nobody worked while goals were parked, or at gates where the next move was not somebody else's, if that was ten minutes or more. Gates that open by themselves with `approve_if` are in it. So is the time after a daemon was killed, until the next one starts.
- **PERSON** has one more line if goals waited for [quick decisions](PIPELINES.md#quick-decisions). That time is a part of the time at gates where you had the next move. If an older pefleet has recorded the arrival, the time counts as that at other gates once the goal has left the gate.
- **CARDS** says how long decisions waited, from the [cards](OPERATING.md#writing-a-card) of this queue. See [below](#how-long-decisions-wait). The line about cards without an answer at the end also says how many of them were at gates where others or the worker had the next move then.
- **AGAIN** is there if a check often asked for a fix in the same step, or goals were often sent back from one.
- **THEME** is a table that is only there if a goal with a [theme](CONCEPTS.md#themes-and-the-focus) was under way:

  ```text
  THEME     GOALS  DONE  WORK   WAITED  PERSON
  inbox     9      6     7h12m  1h40m   3h05m
  docs      2      2     48m    5m      20m
  no theme  14     9     6h30m  2h10m   4h00m
  ```

  WORK is the time of the workers, with launches and errands. WAITED is for a slot or a resource, and PERSON at gates or parked. If others or the worker had the next move at a gate, that time is in a column OTHERS after PERSON, and not in PERSON. The time counts for the theme that the goal had when it came to that place, so another theme counts from the next move on, and the goal is in both lines. How long goals of a theme waited before they started is not recorded, and neither is the theme of a goal in lines that an older pefleet has written.

**These numbers say what happened, and not how much time a change would save.** Whoever no longer waits for one thing may wait for the next. There is no suggestion about people, parked goals and checks, because only you know the reasons. These are the suggestions, and the first two go away once no goal needs them any more:

| Suggestion | When | What can be wrong with it |
|---|---|---|
| Drop a step | Others waited for it, it hardly ever changed the commit, and a later step has all of its resources and checks | A step can be there for something that no key shows |
| `past_limit` for the last step | Goals waited before it although its resources were free | One more worker at a time |
| A higher limit | All slots were taken for most of the time, others were ready, and goals under way hardly waited | Others count as ready if those that they come `after` are done, also if their resources are taken. And the numbers do not show what the limit protects: your tokens, the machine and your own time |
| No higher limit now | All slots were taken, but goals under way waited a lot | If they waited only for slots, a higher limit does help them |

If the limit was `0` for a while, there is no suggestion about slots. If it cannot tell what to change, it says why: too few goals moved, or lines are missing for too much of the time, for example because an older pefleet ran. It still shows what it measured, and with too few goals also causes that are too small for a line otherwise. Only if nothing is recorded for that time, there is nothing to show. After a change, [compare](#comparing-two-periods) the time before it with the time after it. Change one thing at a time, and give it some days. [The design](PATTERN.md#what-holds-up-the-others) has more.

**`insights` or `BOTTLENECK` in `top`?** `top`, and `bottleneck` in [`state`](#the-whole-queue-for-other-programs), answer "What holds up most of the goals in line at this moment?" There, goals that have not started count too, and pefleet goes on from holder to holder up to the last one. `insights` answers "What did goals under way wait for in this period?", with the goal that had it at that moment. It names no single bottleneck, because there can be several in a day.

### How long decisions wait

With several agents, the bottleneck is often the person. These lines of `insights` are about the [cards](OPERATING.md#writing-a-card) of the queue, also those about no goal. Lines about nothing are left out.

- **A card is answered by your first answer in [`inbox`](OPERATING.md#answering), or by a decision about its goal,** whichever comes first. A yes or no at a gate never is in the card, so there it is the moment when the goal was approved, rejected, continued, accepted, reset or set to `done`. The history does not say who did that, so a [verdict from outside](GATES.md#gate-verdicts-from-other-tools), a condition or a [follower](OPERATING.md#who-has-the-next-move) that opens the gate counts too. Only the first answer counts: if an agent has read it and nothing happens, the card is not waiting here, although `inbox` asks you again after a day.
- **If the worker wrote the card before its goal was at the gate,** it waits from the moment when the goal got there. Such a gate was never without a card.
- **An answer in the chat to a question about no goal is not recorded.** The agent only closes the card then. It counts as ended without a recorded answer, like one whose goal was removed, or that was closed before the goal was approved. If lines are missing in the history and nobody knows when the goal left, the end of its card counts nowhere.
- **Each thing counts in the period in which it happened,** with its whole time. A card from yesterday that you answer today is an answer of today, after a day. With a better text, a card keeps the time of the first one.
- **The time until an agent has read an answer** is there only for answers in a card. If another session has read it again with `--take --again`, only that time is known.
- **A gate waited without a card** if none was written until the goal left or the period ended. Each arrival counts, but a goal that comes back from an errand has not arrived again. Gates that open by themselves with `approve_if` are in it. The other gates have the time until their card was written.
- **Cards that are over are deleted after 30 days.** If the period begins earlier than that, pefleet says that it does not know, and not that there were none.

### Comparing two periods

Did a change help? `--compare-since` puts the numbers of an earlier period beside those of the one that `--since` and `--until` name:

| To compare | Type |
|---|---|
| The time since a change with the time before it | `pefleet insights --since "2026-12-13 23:19" --compare-since "2026-12-12 09:00"` |
| The last 24 hours with the 24 before | `pefleet insights --compare-since 2d` |
| Two periods apart from each other, such as two days without the night | All four options, as below (one line is left out there) |

The earlier period ends at `--compare-until`, or else where the later one begins. The two may touch, but not overlap.

```text
$ pefleet insights --since "2026-12-14 09:00" --until "2026-12-14 23:00" --compare-since "2026-12-13 09:00" --compare-until "2026-12-13 23:00"
BEFORE  2026-12-13 09:00:00 to 2026-12-13 23:00:00, 14h00m, limit 2, 3, 4, 5, 6
AFTER   2026-12-14 09:00:00 to 2026-12-14 23:00:00, 14h00m, limit 6, 4
Incomplete: for 9% of the time of goals under way before, nobody knows where they were
Incomplete: for 1% of the time of goals under way after, nobody knows where they were

GOALS                                   BEFORE       AFTER        DIFFERENCE
done                                    45           72           +27
done per 24 hours                       77           123          +46
done after `land`                       29%          90%          +61 points
done after `await-review`               71%          10%          -61 points

WAITED, PER GOAL DONE                   BEFORE       AFTER        DIFFERENCE
land, while step land used it           0s (0)       5m54s (42)   +5m54s
suite, while step suite used it         2m47s (17)   0s (0)       -2m47s
a slot                                  1m50s (11)   18s (29)     -1m32s
suite, while step land used it          1m19s (12)   0s (0)       -1m19s
land, which a goal parked at land held  0s (0)       9s (21)      +9s
other                                   7s           5s           -2s
total                                   6m02s (20)   6m27s (64)   +25s
under way in line at the start          0            1            +1
under way in line at the end            5            0            -5

WORKED, PER VISIT TO THE STEP           BEFORE       AFTER        DIFFERENCE
design                                  17m21s (32)  18m42s (12)  +1m21s
impl                                    26m52s (47)  32m05s (68)  +5m13s
suite                                   2m37s (35)   -            -
land                                    3m19s (13)   4m57s (65)   +1m38s

SLOTS, READY AND PERSON                 BEFORE       AFTER        DIFFERENCE
all slots taken                         46%          38%          -8 points
ready to start at the end               -            3            -
waited to start, per goal done          -            6m20s        -
at gates, per goal done                 9m24s        18m10s       +8m46s
parked, per goal done                   2m13s        9s           -2m04s
held up by parked goals, per goal done  5s           9s           +4s
nobody worked while goals were there    11%          19%          +8 points

CARDS                                   BEFORE       AFTER        DIFFERENCE
gates without a card, per goal done     9m24s (52)   18m10s (78)  +8m46s

AGAIN, PER 100 VISITS TO THE STEP       BEFORE       AFTER        DIFFERENCE
sent back from await-review             2 (51)       8 (77)       +6

(N) is the number of goals that waited, of visits that ended, of answers, or of gates without a card. - is not known, or there is nothing to divide by.
```

Here, the line has moved from the step `suite` to the step `land`, and a goal waits as long as before.

- **Waiting, and the time for a person, are divided by the goals that got done,** because the periods can differ in length and in how many goals there were. A cause that has a line in one of the periods has its number in both.
- **Work, fixes and goals sent back are divided by the visits to the step that ended in the period,** because not every goal has every step. A visit ends when the goal goes on, is sent back or leaves the queue. One that comes to a step again after a rejection makes another visit, so more rejections also mean more and shorter visits.
- **Slots, and the time in which nobody worked, are parts of the period.** Numbers of goals are as they are.
- **Cards and answers** are as they are, and so are the median and the longest time. Time at gates without a card is divided by the goals that got done. The block is missing if neither period had a card or a goal at a gate.
- Everything is rounded, so the lines can miss the total by a few seconds.
- What was 0 in both periods has no line. Suggestions and single goals are only in the answer about one period.
- **It says so if it cannot tell whether anything is different:** fewer than 10 goals got done in a period, or it is unknown for more than a tenth of the time where goals were. The numbers are there all the same. If nothing is recorded for a period, there is nothing to compare.

**It says what is different, and not why.** This is how it can mislead:

- Goals are not alike, and other things change too. The limits of goals at once are at the top, but changes of prompts, checks and pipelines are not recorded.
- If the lines `done after` differ much, as above, the goals had other pipelines, and so other reasons to wait.
- Goals that wait in the same line are not independent. One bad hour looks like ten slow goals, so take at least two days.
- A goal that is under way at the border gives its time to both periods, and counts as done only where it gets done. That evens out if about as many goals are under way at the beginning of a period as at its end. If they pile up, the time for each goal or visit looks too long, and if a pile gets done, too short. Goals that are removed before they are done make the time for each goal done longer. The shorter the period, the more this matters.
- What the history does not record is taken from today's settings in both periods. So a change of `PEFLEET_PARK_HOLDS` does not show: the time before counts as if it had been so already.

### For other programs

`insights --json` prints one JSON object on one line, here spread out and shortened:

```json
{"from":1797161280,"to":1797166666,"complete":true,"why_not":null,"moved":24,"known_secs":40786,"unknown_secs":0,
 "limits":[{"at":1797161280,"limit":4}],"done":[{"goal":"search","at":1797161913,"last_step":"land"}],
 "waiting":[{"before":"land","kind":"resource","name":"suite","used_by":"suite","holder":"working","slots_full":true,"secs":1797,"goals":["tags"]}],
 "in_line":{"start":1,"end":3},"slots":{"full_secs":5259,"ready_secs":3120},"not_started":{"waited_secs":4860,"end":2},
 "person":{"gate_secs":4736,"quick_secs":0,"quick_goals":0,"parked_secs":2949,"alone_secs":0,"waits":[{"goal":"search","step":"impl","state":"parked","quick_decision":false,"secs":2899,"still":false}]},
 "cards":{"written":6,"answered":5,"decided":4,"to_answer":{"median_secs":550,"longest_secs":1035},"unanswered":0,"waiting":[{"name":"tags","goal":"tags","secs":980}],
  "without_card":{"gates":2,"secs":1265,"longest_secs":760,"before_card_secs":510},"taken":1,"to_take":{"median_secs":40,"longest_secs":40},"not_taken":0},
 "steps":[{"step":"suite","ended":10,"working":1610,"held":{"suite":1610},"passed":10,"same_commit":10,"fixes":[],"sent_back":0}],
 "themes":[{"theme":"inbox","goals":9,"done":6,"working_secs":25920,"waited_secs":6000,"person_secs":11100}],
 "suggestions":[{"kind":"drop_step","step":"suite","repeated_by":"land"}]}
```

All times are in seconds since 1970, and durations in seconds. Those of several goals at once are added up.

| Key | Meaning |
|---|---|
| `from`, `to` | The period. If the history begins later than you asked, `from` is its beginning |
| `complete` | `false` if it is not known for every moment where the goals under way were, or if nothing is recorded. A goal that is gone from the queue without a line, for example because an older pefleet removed it, does not count from its last line on, and does not change this |
| `why_not` | Why there are no suggestions, whatever the numbers are: `no_history`, `few_goals` (fewer than 5 moved) or `holes` (too much time is unknown). Otherwise `null` |
| `moved` | How many goals came to another step or state |
| `known_secs`, `unknown_secs` | The time of goals under way for which it is known where they were, and the one for which it is not |
| `limits` | `limit` of goals at once when the period began, and each other one with the time `at` which a daemon began with it |
| `done` | The goals that got done, with `goal`, `at` and `last_step`. Not those that a person has set to `done` before they started |
| `waiting` | What goals under way waited for, the largest first. Each combination is there, also a short one |
| `in_line` | How many goals under way waited at the `start` and at the `end`. Those that had not started are in `not_started` |
| `slots` | `full_secs` is how long all slots were taken, and `ready_secs` the part of it in which other goals had not started although those that they come `after` were done. Their resources may have been taken. `null` if that is not known for all of it. A goal that you add counts only from the next move of any goal on |
| `not_started` | The goals that `ready_secs` is about. `waited_secs` is how long they waited while all slots were taken. Here, the time of several goals is added up, and in `ready_secs` it is not. `null` if `ready_secs` is. `end` is how many there were at the end of the period, also with free slots, or `null` if that is not known |
| `person` | `gate_secs` and `parked_secs` are the time of goals at gates and of parked ones. `others_secs` and `worker_secs` are the parts of `gate_secs` in which a [follower](OPERATING.md#who-has-the-next-move) said that others or the worker had the next move. `quick_secs` is the part of `gate_secs` for [quick decisions](PIPELINES.md#quick-decisions) where you had the next move, and `quick_goals` the number of these goals. `alone_secs` is how long nobody worked although a daemon ran, while a goal was parked, or at a gate where the next move was not somebody else's. A daemon that was killed counts as running until the next one starts. `waits` says where goals waited for a person, the longest first: `goal`, `step`, `state` (`gate` or `parked`), `secs` in the period, with all visits together, whether that was for a quick decision (`quick_decision`), and whether it waits there now (`still`), whenever the period ended. It adds up to `parked_secs` and what is left of `gate_secs` without `others_secs` and `worker_secs`. `elsewhere` is the same for the time of others and of the worker, with `goal`, `step`, `next` (`others` or `worker`), `secs` and `still` |
| `cards` | [How long decisions waited](#how-long-decisions-wait), see below. `null` if cards from this period may have been deleted, if the cards cannot be read, or if nothing is recorded |
| `steps` | The steps at which goals were, see below |
| `themes` | Where the time of the goals of each [theme](CONCEPTS.md#themes-and-the-focus) went, see below. `[]` if no goal had one |
| `suggestions` | `kind` is `drop_step` (`step`, and `repeated_by` is the later one), `past_limit` (`step`), `raise_limit` (`limit` is the one at the end of the period) or `keep_limit` (the same). The last one says what not to do |

In `waiting`:

| Key | Meaning |
|---|---|
| `before` | The step that the goals waited to begin |
| `kind`, `name` | `resource` with its name, `slot` or `other`. `name` is `null` for the last two |
| `used_by`, `holder` | The step of the goal that had the resource, and whether that was `working`, on an `errand` or `parked`. If several had it, the one that had been there longest. Otherwise `null` |
| `slots_full` | Whether all slots were taken as well |
| `secs`, `goals` | How long, and which goals |

In `cards`:

| Key | Meaning |
|---|---|
| `written`, `answered` | How many cards were written, and how many got their first answer. These need not be the same cards |
| `decided` | The part of `answered` that was a decision about the goal, and no answer in the card |
| `to_answer` | `median_secs` and `longest_secs` from a card to its first answer. `null` without an answer |
| `unanswered` | How many cards ended in the period without a recorded answer |
| `waiting` | The cards without an answer at the end of the period, the oldest first: `name`, `goal` (`null` for a question about none) and `secs` since it was written |
| `unanswered_elsewhere` | How many of these were about a goal at a gate where the follower had said by then that others or the worker had the next move |
| `without_card` | `gates` is how often a goal was at a gate without any card, `secs` how long in the period, and `longest_secs` the longest of them. `before_card_secs` is how long the others waited until their card was written |
| `taken`, `to_take` | How many answers an agent has read, and `median_secs` and `longest_secs` from the answer to that. `null` if there were none |
| `not_taken` | How many answers no agent had read at the end of the period |

In `steps`:

| Key | Meaning |
|---|---|
| `step` | The name. Steps with the same name in different pipelines count together |
| `ended` | How many visits to the step ended, because the goal went on, was sent back or left the queue. Not if it only waited to begin the step, or if a line is missing in between |
| `working` | As in [`times --json`](#where-the-time-goes) |
| `held` | For each resource, how long goals at this step had it, also parked ones unless `PEFLEET_PARK_HOLDS` is `0` |
| `passed`, `same_commit` | How many visits led on to the next step, and in how many of them the commit was the same before and after. Only those count for which both are recorded. That is never so for the first step and the last one, nor after a rejection |
| `fixes` | Each `check` that asked for a fix here, and how many `times` |
| `sent_back` | How often a goal was sent back from here |

In `themes`, with the most work first:

| Key | Meaning |
|---|---|
| `theme` | The name, or `null` for goals without a theme. They are the last entry |
| `goals`, `done` | How many of its goals were under way or got done, and how many of these got done |
| `working_secs` | How long they worked, with launches and errands |
| `waited_secs` | How long they waited for a slot or a resource. Not the time before they started, because the history does not say which goals that was about |
| `person_secs` | How long they were at gates or parked, without `others_secs` |
| `others_secs` | How long they were at gates where others or the worker had the next move, as a [follower](OPERATING.md#who-has-the-next-move) said |

With `--compare-since`, there is another object:

```json
{"doubts":[{"period":"after","why":"few_done"}],
 "numbers":[{"what":"waited","kind":"resource","name":"suite","used_by":"suite","holder":"working","unit":"secs_per_done","before":167,"after":0,"difference":-167,"counts":{"before":17,"after":0}}],
 "before":{"from":1797120000},"after":{"from":1797206400}}
```

| Key | Meaning |
|---|---|
| `doubts` | Why nobody can tell whether something is different, for each `period` (`before` or `after`). `why` is `no_history`, `few_done` (fewer than 10 goals got done) or `holes` (too much time is unknown). Empty if nothing speaks against it |
| `numbers` | What the text shows, in the same order, and also what is 0 in both periods |
| `before`, `after` | All that `insights --json` prints about each period, here shortened |

In `numbers`:

| Key | Meaning |
|---|---|
| `what` | `done`, `done_rate`, `done_after` (with `step`), `waited` (with `kind`, `name`, `used_by` and `holder` as in `waiting`), `waited_other`, `waited_total`, `in_line_start`, `in_line_end`, `worked` (with `step`), `slots_full`, `ready_end`, `waited_to_start`, `at_gates`, `at_quick_gates` (only if one of the periods has such time), `parked`, `held_by_parked`, `alone`, `cards_written`, `cards_answered`, `answer_median`, `answer_longest`, `cards_waiting`, `cards_waiting_longest`, `take_median`, `take_longest`, `without_card`, `before_card` (those from `cards_written` on only if one of the periods had a card or a goal at a gate, or if its cards are not known), `fixes` (with `step` and `check`) or `sent_back` (with `step`) |
| `unit` | `goals`, `cards`, `secs` (divided by nothing), `goals_per_day`, `percent_of_done`, `secs_per_done`, `secs_per_visit`, `percent_of_time` or `per_100_visits`. The visits are those to the step that ended in the period |
| `before`, `after` | The values, rounded to whole numbers. `null` if a value is not known, or if there was nothing to divide by |
| `difference` | `after` minus `before`, or `null` if one of them is |
| `counts` | How many goals waited, or how many visits to the step ended, `before` and `after`. For `answer_median` and `take_median` it is the number of answers, and for `without_card` that of the gates. Each is `null` if nothing is recorded for that period, or if its cards are not known. `null` as a whole for numbers about neither |

All of these keys are always there. They can still change, because they are [not promised yet](STABILITY.md#not-yet). What is missing in the history stays unknown: whether a goal at a gate with `hold` kept its resources, whether parked goals held theirs (today's setting counts), and changes of prompts, checks and pipelines. The numbers from which on there is a line or a suggestion can change.

## The queue on the whole screen

Both this view and the [browser snapshot](#a-queue-in-the-browser) require the [separate dashboard](INSTALL.md#dashboard). Core forwards the arguments to `pefleet-dashboard top` or calls `pefleet-dashboard html`. It sets `PEFLEET_PROGRAM` to the absolute path of the running core executable. The dashboard calls that executable directly for `state` in the original directory and environment, preserving queue and sandbox selection. File input needs no queue.

`pefleet top` shows how the queue is: who works on what, what needs you, who waits for whom, and how it came to that. It looks again each second, whether or not a daemon runs. It only looks: it changes nothing, takes no lock and asks no terminal. If you want to know what you have to decide and why, [`pefleet inbox`](OPERATING.md#everything-that-needs-you-in-one-place) shows that.

**It also shows what the workers run.** Such a command can contain a secret, so use `--no-text` if others can see your screen. Reasons and notes stay, and they can quote a worker or the output of a command.

- **The graph at the top** shows how many records the workers wrote, with the newest on the right. The height of a column is their number in the minute before it, and the number at the top left is the end of the scale. An orange `▴` below it is a goal that got done at that time.
- **The first line** ends with the [themes in focus](CONCEPTS.md#themes-and-the-focus), if there are any and there is room. With several queues they are left out, because each has its own.
- **LINE** has a column for each step and a mark for each goal. `BOTTLENECK` names a resource that most of the waiting goals wait for.
- **NEEDS YOU** has the goals that cannot go on without you. For a worker [at a dialog](OPERATING.md#a-worker-at-a-dialog), which has a `?`, answer in its terminal. [Quick decisions](PIPELINES.md#quick-decisions) come first. Gates that [`inbox`](OPERATING.md#everything-that-needs-you-in-one-place) hides, because others or their worker have the next move there, are left out, and a dim line at the end counts them, as in `28 wait for others or their worker`. In the small view, that is `+28 elsewhere` after the title.
- **TRACE** has a line for each goal, up to the last 3 hours. For longer spans, **FLOW** shows how many goals were in which state. A dotted line means that nothing is known about this time.

On a terminal with less than 110 columns or 38 lines, there is a **small view** with words instead of curves: what needs you, who is at work, who waits for what, and what comes next. The marks after a name are the steps of the goal: `●` is over, `◐` is where the worker is, `○` comes later or waits for its turn, `◆` is a gate that needs you and `◇` a later one, `?` is a worker at a dialog, and `!` is parked. If there is not enough room, names become a number such as `+3`. The terminal needs at least 40 columns and 8 lines.

**To see more of a goal,** select it and press enter: why it needs you, its [theme](CONCEPTS.md#themes-and-the-focus), what it waits for and what it holds up, how long it was at each step, what you can type to let it go on, how to see its worker, and the command that shows its changes. `top` runs none of these commands by itself, and only the last one for you, with `d`. One that needs several lines has a `\` at their ends, so that a shell takes it as one. A `+3` opens the same way, and shows that part alone.

- **LINK** shows the address reported by the [follower](OPERATING.md#who-has-the-next-move), such as a pull request. Without a link, **BRANCH** shows the branch unless **DIFF** already names it.
- **RECENT** shows the latest request for a fix from a check, start or return of an errand, and rejection, newest first. The step after “sent back to” is where work resumes. Only events still in [the last 100 events](#the-whole-queue-for-other-programs) since the last reset or removal count. A busy queue can push older events out of view.

| Key | What it does |
|---|---|
| `↑`, `↓` | Select a goal, or a `+3` |
| enter, esc | Open what is selected, and go back |
| `?` | Show the keys, and what the marks mean |
| `d` | Show [what the goal has changed](#the-diff-of-a-goal): the one that is open, or else the one that is selected |
| `t`, `T` | Show a longer or a shorter time: 1, 3, 12 or 24 hours, or 7 days. Only the large view shows it |
| `m` | Stop what moves only for decoration, or start it again. `--still` begins without it |
| `tab` | With [several queues](#several-queues), show the next one alone, and after the last one all of them again |
| Ctrl-L | Draw everything again |
| `q`, Ctrl-C | Quit |

If the queue cannot be read, the view stays as it was for up to 3 seconds, because somebody may be writing the file. After that, NEEDS YOU says why, and the goals come back as soon as the queue can be read. If only a value in there is wrong, NEEDS YOU says which, and the goals stay in view. If what is shown is more than 15 seconds old, for example because a disk does not answer, the first line says how old it is. `top` keeps the settings from its start, so start it again after you have changed `pefleet.conf`.

`pefleet top --from FILE` shows a file instead, with what [`pefleet state --work`](#the-whole-queue-for-other-programs) has printed, and reads it again each second. [`crates/pefleet/tests/texts/top.json`](../crates/pefleet/tests/texts/top.json) is an example. `t` cannot show more of the past than the file has.

**Colors:** if `COLORTERM` is `truecolor` or `24bit`, the terminal gets exact colors, otherwise the nearest of 256. With `NO_COLOR`, or if `TERM` is `linux`, there are only bold, dim and reversed characters. TRACE and FLOW then show a step by its first letter, and FLOW has `.` for waiting and `!` for parked.

With `--terminal-colors`, `top` takes the background, the text and the palette that you have chosen for your terminal, as [`inbox`](OPERATING.md#everything-that-needs-you-in-one-place) always does. A color means the same as before. But a palette has no shades, so what is old or over is only faint, what is new is not brighter, and panels have no tint.

**Characters:** some terminals give lines, blocks or marks two columns, for example when they are set up for Japanese. So `top` asks the terminal at its start, and takes others such as `+-|`, `*`, `o` and `!` in place of those. It takes them for everything if the terminal does not answer within 0.2 seconds, which can happen over a slow connection, if the locale (`LC_ALL`, `LC_CTYPE` or `LANG`) is not UTF-8, or with `--ascii`. In names and texts, only these same characters are replaced.

### The diff of a goal

`d` shows what the branch of a goal has changed since it left the branch that the work goes to, in the pager that you have set for git. When you close the pager, the view comes back as it was.

- Changes that are not committed yet are not in there, and after a merge there are none any more. If there is nothing to show, you are told so.
- Many pagers end by themselves if everything fits on the screen. So if the pager ends within 2 seconds, or if git fails, press any key to go back. If git itself needs longer than that for a short diff, the view can come back too early. Press `d` again then.
- `d` does nothing for a goal without a worktree, such as one that has not started.
- It changes nothing, and takes no lock that could be in the way of the worker. It does not use a program that you have set with `diff.external`, but the pager can be one such as `delta`.
- With `--from FILE`, git looks at the directory that the file names, so this only works on the computer that the file is from. git uses the settings of that repository, which can start programs, so do not press `d` with a file that you do not trust.
- If `top` is told to end by a signal, it does so when you close the pager.

### Several queues

`pefleet top --all` shows all your queues in one view, from every directory in which other commands of pefleet work, and outside of repositories. The name of the queue comes before each goal, as in `web/search`, cut if it is long, and steps of the same name share a column. The first line has the slots of each queue, or `NO DAEMON`. `tab` shows one queue alone.

- **pefleet knows a queue from the first start of its daemon.** The daemon leaves a note about where its queue is in `~/.local/state/pefleet/queues`, or below `XDG_STATE_HOME` if you have set that. If it cannot write the note, the log says so, and the daemon goes on. You can delete a note at any time, and the next start of the daemon writes it again.
- Shown are the queue of the directory you are in, and those with a daemon or an open goal. If two projects have the same name, the directories above them come before it.
- **The name of a queue** is that of its repository. With `PEFLEET_HOME` or outside of a repository, it is the directory above a home such as `.pefleet`, `.local/pefleet` or `.state`, and any other home has its own name. Of two queues in one project, the one that is not in `.pefleet` has its place behind the name, as in `web/.local`. [`inbox`](OPERATING.md#everything-that-needs-you-in-one-place) uses the same names and does not cut them.
- **`--all` runs the `pefleet.conf` of each queue that it knows**, as every command in that repository does. If the directory of a queue [has become part of its repository](REFERENCE.md#where-the-state-is), nothing in there is used, and the queue is not shown. Here this also counts for a queue whose daemon was started with `PEFLEET_HOME`. You are told why when `top` starts, and see it again when you quit.
- `PEFLEET_*` variables in your environment do not count for the other queues. What you have set only in the environment of their daemon is not known, except for `PEFLEET_HOME`.
- **In a [sandbox](REFERENCE.md#trying-things-in-a-sandbox),** `top` and `inbox` show only the queues of that sandbox, with `SANDBOX` in the first line. Queues of a sandbox are never in your ordinary views.
- `top` looks for queues when it starts. Start it again to see one that is new.
- Before there is a view, `top` reads the settings of one queue after the other, so a `pefleet.conf` that takes long holds it up. After that, if one queue gives no answer, the others go on, and the first line says how old it is.

`pefleet state --all` prints the same queues as JSON, one line for each, and `top --from FILE` shows such a file too.

## A queue in the browser

This view requires [pefleet-dashboard](INSTALL.md#dashboard).

To see what needs you and which goals hold up others, run these in the project:

```bash
view=$(mktemp -d) && pefleet state --html > "$view/queue.html" && printf '%s\n' "$view/queue.html"
```

Open the printed file with your browser's **Open File** command. The page needs no server, scripts or network. It shows one queue at the local time printed at the top. **Reloading alone shows the old snapshot.** To refresh in the same shell, run `pefleet state --html > "$view/queue.html"` again and reload after it succeeds. If it fails, disregard the page. Delete the file when finished.

Goals that need you come first, excluding gates that wait for others or a worker. If the queue is damaged, a warning replaces all rows. The other groups show work in progress, goals that wait and finished goals. Step numbers include the current step. Elapsed time starts when the goal entered its current state. Unknown means the record is missing or the time is in the future. A quiet worker has reached the same silence threshold as in [the state object](#the-whole-queue-for-other-programs). If the daemon is down, a running goal may still be listed.

Use `--html` alone. It reads the same state as plain `pefleet state` and changes nothing. It shows categories of reasons and leaves out messages, prompts, commands, links to issues and transcript text. Keep the file private. Project, goal, step and resource names are visible. Use `pefleet list` to check the current reasons before deciding.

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
- If it can be read, but [a value in there is wrong](OPERATING.md#the-daemon) or two goals have the same ID, `queue.problem` says where, and all goals wait. `goals` and everything else are there as usual, and the exit code is 0.
- `--all` prints one object for each of [your queues](#several-queues), each on a line of its own. The exit code is then 0 even if a queue cannot be read, and there may be no line at all.

### Live updates for several queues

`pefleet state --all --stream [--work] [--span 3h]` keeps writing complete single-queue objects, one per line, flushing each as it is ready. There is no global order or boundary between rounds. Use the absolute `queue.home` as identity and replace that queue's previous sample. Use ordinary `state --all` for a snapshot. Only `--work` includes tool text. Live `top --all` requests it unless you give `--no-text`.

Core discovers queues and loads settings once at startup. Restart for new queues, settings or a different span. After discovery, each queue updates independently about once a second. A first read taking over three seconds produces a problem object with `queue.problem` set to `no answer yet`. Later delays leave the old `as_of` in effect. Silence alone never removes a queue.

Keep the local queue even when idle. In this stream its `queue.call` is exactly `pefleet`. Treat this field as text and never execute it. Another queue appears while it has a daemon, a problem or a goal whose status differs from `done`. When all three conditions cease, one last object reports that idle state. Remove that row until it becomes active again. If only idle remote queues are known, the stream can stay silent. With no known queues it ends successfully without output. Closing the pipe ends it even during silence. The stream cannot be combined with `--html`.

### State fields

All times are in seconds since 1970, and durations in seconds.

| Key | Meaning |
|---|---|
| `as_of` | The time at which all of this is right |
| `queue` | `name` of the project, `home` (the directory with the state), `call` (how to call pefleet for this queue in the directory and environment in which you have called `state`: `pefleet`, or with `--all` also such as `cd /path/web && pefleet`), `problem` and `sandbox` (the directory of the [sandbox](REFERENCE.md#trying-things-in-a-sandbox), or `null`) |
| `daemon` | `pid`, `version` and `since` of the daemon, or `null` if none runs. The last two are `null` if the history does not know it |
| `slots` | `limit` is the `PEFLEET_MAX_PARALLEL` that the daemon goes by, or that of the settings if that is not known. `taken` can be higher, because of steps with `past_limit` and [urgent goals](CONCEPTS.md#who-goes-first). It is `null` if the queue cannot be read |
| `resources` | Each resource with its `name` and the goals in `held_by`, which is empty if nobody has it. With several [places](CONCEPTS.md#several-places), it can be free although somebody is in there |
| `order` | The goals that wait for their turn, the next one first. See [Who goes first](CONCEPTS.md#who-goes-first). Goals that need something that only a person can free are not in it. Those behind a worker at a dialog are, because it can go on by itself |
| `focus` | The [themes](CONCEPTS.md#themes-and-the-focus) whose goals go first, the most important one first, or `[]`. It is also `[]` if the key in `queue.json` cannot be read. `pefleet check` and `list` say so then |
| `bottleneck` | What most goals in line wait for in the end, or `null`. See below |
| `disk` | Why no new goal starts, if [little disk space](OPERATING.md#when-little-disk-space-is-left) is left, or `null`: `path` (on that disk), `limit` and `needed` (so many bytes have to be free before goals start again), `since` and `text`. It is what the last round has found |
| `usage_limit` | The [usage limit](OPERATING.md#when-the-agents-have-reached-their-usage-limit) that goals wait for, or `null`: `since`, `until` (`null` if the agent has not said when it ends), `again_at` (when the workers are told to carry on) and `text`. If there are several, it is the one that lasts longest |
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
| `from` | The address of the [issue](ISSUES.md) that it was made from, or `null` |
| `fits` | Why the goal [fits the policy for new goals](OPERATING.md#a-policy-for-new-goals), as it was added or taken over with it, or `null` |
| `theme`, `focus_place` | The [theme](CONCEPTS.md#themes-and-the-focus) of the goal, and the place of that in `focus`, from 1 on. Each is `null` if there is none |
| `steps` | All steps, with `name`, `gate` and `resources` |
| `since` | Since when the goal has been in its present state, or `null` if that is not known or it is not under way |
| `done_at` | When it got done |
| `needs_person` | What only a person can do, or `null`, as while the [conditions](GATES.md#gates-that-open-by-themselves) of a gate are being asked. `why` is `gate`, `park`, `ready` (a parked goal that meets its conditions by now), `watch` (a watcher found something at a done goal, or could not do its work), `dialog` (the worker is [at a dialog](OPERATING.md#a-worker-at-a-dialog) and has to be answered in its terminal, also during an errand) or `check` (a check whose answer nobody needs any more does not end, and keeps its resources, also while conditions are being asked). `since` can be `null`. `text` is what there is to know, `gate` the name of the gate, `commit` the one that the goal had when it got there, `quick_decision` whether the gate needs only a [quick decision](PIPELINES.md#quick-decisions), and `paused_since` since when a person has [paused](OPERATING.md#pausing-a-goal-at-its-gate) the goal there, or `null`. With `watch`, `broken` is `true` if no watcher has found anything: each of those with a note is broken or could not run |
| `next_move` | Who has the next move at the gate, if a [follower](OPERATING.md#who-has-the-next-move) has said it, as in [`gates`](GATES.md#the-keys-of-gates). During an errand, it is what the follower said last, and `busy_with` says the rest. `needs_person` stays as it is |
| `waits_elsewhere` | `others` or `worker` if the goal waits at a gate for somebody else and not for you, as [`inbox`](OPERATING.md#everything-that-needs-you-in-one-place) decides it from `next_move`. Otherwise `null`, also without a follower, and whenever pefleet itself has something for you there. NEEDS YOU in `top` leaves such goals out. `needs_person` stays as it is |
| `waits_for` | What a goal waits for that has not started or waits for its turn. `kind` is `after` (the goal in `goals` has to be done, or to come to `step`), `resource` (the `goals` hold it, and with several places one of them is enough), `turn` (it is free, but the one in `goals` goes first), `slot`, `check` (a check of the goal itself has to end), `disk` (little disk space is left) or `usage_limit` (a new worker would meet the usage limit that another goal has met). Empty if the next round starts the goal |
| `passed` | How often you have [put another goal ahead of it](OPERATING.md#changing-a-goal-in-the-queue), or `0`. It ends when the goal starts. Being passed because of [who goes first](CONCEPTS.md#who-goes-first) does not count |
| `holds` | The resources that it holds |
| `holds_up` | The goals that cannot go on before this one does, also because of others in between. If it shares a resource with several places, another holder can let go of it first |
| `quiet`, `record_at` | How long the worker has been silent, as QUIET in `list` and without the time that the machine [slept](TROUBLESHOOTING.md#when-the-machine-sleeps), and when it wrote its last record. `null` if it is not at work |
| `doing` | What the worker is doing, or `null` if it is not at work: the call of a tool that has not ended, with `open` as `true`, or else the last one since the request: `tool`, `at`, `open` and `text` |
| `busy_with` | `check` while a check runs for the goal, `errand` while its worker is on one, otherwise `null` |
| `usage_limit` | The usage limit that its own worker has met, with the same keys as for the whole queue, or `null`. `again_at` is `null` while the worker tries again |
| `activity` | The number of records that the worker wrote in each of the last 60 minutes of the clock, the present one included, or `null` if it is not at work |
| `times` | The keys `since`, `complete`, `now` and `steps` of [`times --json`](#where-the-time-goes) |
| `branch`, `worktree`, `target` | Where the work is and where it goes |
| `worker` | `name` and `terminal` of the worker, whether or not it still runs. `null` if there has been none or the goal is done. `look` is the command that shows the worker, or `null` if its terminal shows it by itself, as Herdr and Rex do |
| `commands` | What you can type as it is to let a goal go on that needs you: `approve` at a gate, `continue` for a parked goal unless another one has a resource that it needs, and `accept` before that if the goal meets its conditions by now. `[]` in all other cases, and for a parked goal also during a check. Rejecting also needs your feedback, so it is not here |
| `diff` | The program with its arguments that shows what the goal has changed, or `null` if there is no worktree or no branch that the work goes to |

There is a `bottleneck` if at least three goals wait for the same in the end, these are more than half of those in line, and three of them have waited for five minutes. For this, pefleet goes from each goal to the one that holds what it needs, and on to what that one waits for. `kind` is `resource` (a goal at work has the one in `name`), `person` (the goal in `name` needs one, or its worker is at a dialog) or `slot`. `goals` are those that wait, and `since` is when the third of them began to. Goals that come after others do not count, because that is how you planned it, and neither do those that wait for disk space or the end of a usage limit. This is about the present. [`insights`](#finding-the-bottleneck) is about a period.

These keys [keep their meaning](STABILITY.md), except for [what can still change](STABILITY.md#output-that-can-still-change). All of them are always there, also if there is nothing to say. Later versions can add keys, and values of `kind`, `why`, `state`, `event` and `busy_with`, so ignore what you do not know. The wording of texts and the order of `goals` can change.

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

### Comparing two goals with an agent directing two workers

Would a person use fewer tokens by giving two edits to pefleet or by asking one
agent to delegate them? Compare **one batch** in each mode. A director can
discuss both tasks in one answer, so there is no honest split of its costs
between tasks. No live results are available. Leave the comparison open.

**Decision before spending anything.** Ask the account owner for one trial
on a disposable machine with Claude Code and a dedicated metered account.
Allow only the model service and local work on the toy repositories. Budget
for five agent starts (two workers on each side and one director). For planning,
allow about $0.20 per start, about $1 total, with considerable uncertainty
from context and tool calls. This is a budget assumption, not measured usage.
Require an enforceable $2 total limit including retries and a five-minute
deadline per batch. Stop at either limit, an access prompt or an unexpected
agent. On abort, shut down the disposable environment. Stopping the
daemon alone leaves workers running. Without explicit approval, isolation
and a hard cap, run only the
[fixture test](../crates/pefleet/tests/outside/compare_tokens.rs).

#### Before either run

1. Make an empty Git repository with a single empty commit. Record its SHA.
   Prepare two fresh copies from it per mode, one per worker (pefleet creates
   its own worktrees from that commit). Use no remote, project instructions,
   hooks or plugins. Keep the director in a new directory with access to its
   two copies. Keep transcripts private in a separate, empty configuration
   directory per mode. Before timing, set up account access and trust only
   the trial directories. Check that workers inherit this configuration and
   that `PEFLEET_TRANSCRIPT_ROOT` names its projects directory. Record
   pefleet revision, Claude Code version, exact
   model ID, effort, permission settings and tool list. Pin the same values
   for every worker and the director. Give only the director the extra ability
   to delegate. Verify the model in the records. If a setting cannot be
   matched, record the difference and withhold conclusions.
2. Use these exact requests, replacing NAME with the goal ID in the common
   ending. Give each worker only its own task and the ending.
   - **red** — Create red.txt containing the two lines apple and cherry, in that order.
   - **blue** — Create blue.txt containing the two lines sky and sea, in that order.
   - **Ending** — Use UTF-8 with LF after each line. Commit only NAME.txt in one commit. Do not delegate. Reply with the filename.
3. Run pefleet first, then the director. Start a monotonic clock just before
   submitting the batch (first add or director message). Allow two concurrent
   workers. For pefleet, stop timing when both goals show `done` and both
   workers are quiet. The daemon stays up for unmerged goals. For the
   director, wait for its final reply and both workers to finish. Record a
   timeout if the batch misses the deadline. Include scheduling, waits,
   corrections and final replies. Record seconds once per batch.
   Do the same independent acceptance check afterwards in each worker's
   checkout. Require one commit above the base, only the named regular file
   tracked, and a clean working tree. Check the file bytes
   with `printf 'apple\ncherry\n' | cmp - red.txt` and
   `printf 'sky\nsea\n' | cmp - blue.txt` respectively. Record pass or fail
   for each, even on timeout.

#### What to count

- **pefleet** — A person submits `red` and `blue` to a fresh stopped queue
  with `add`, using the default single step and no reviews. Start it with
  `PEFLEET_MAX_PARALLEL=2`. No personal agent runs here. The human and scheduler make no
  model calls. After completion and the next accounting round, before cleanup,
  save `pefleet times --tokens --json` privately as `times.jsonl`. Stop
  the trial daemon and keep the branches separate for verification. Use each
  goal once. The main step already includes recorded retries and subagents.
- **Directed** — In one fresh session send this first message, appending
  the two complete requests and their respective absolute working directories.
  Keep the backticks around the marker.

  ~~~text
  Batch `compare-pair`. Start two same-model subagents in parallel, one per
  directory. Pass each its request verbatim. Wait for both, report each
  result in one line and stop. Do not edit files or start other agents.
  ~~~

  The queue report cannot see this operator. The offline example asks the
  same Claude Code driver for the session starting at the marker. This counts
  the director and its native subagents together. Never add their files or
  a provider total again. Keep retries within the original sessions. Count
  new replies, even when the text repeats. Multiple records of one answer ID
  count once. No manual restarts or reruns.

From the source checkout, with absolute paths to the director's private
Claude Code projects root, its starting directory and the saved queue report:

```bash
export CARGO_TARGET_DIR="$PWD/target/scratch/build"
cargo run -p pefleet --example compare_tokens -- "$projects" "$director" < "$report"
```

The two values are **lower bounds by model**. An unfinished, missing or duplicate goal,
incomplete requests, unknown step usage or an unreadable director session
can leave a side `null`. Keep the known side. Never replace unknowns with zero.
Check privately that exactly one marked session, both child transcripts,
all attempts and final replies are present. A missing child with no recorded
launch, a cut final line or work after accounting can escape detection.
Mark any gap, interrupted run or independently launched process incomplete
even with numeric output. Keep raw records, paths and IDs out of the report.

Record one row per mode and model, dated in UTC, with the setup above:

| Mode | Model | Seconds | Red | Blue | Retries | Fresh input | Cache write | Cache read | Output | Gaps |
|---|---|---|---|---|---|---|---|---|---|---|
| pefleet | pending | — | — | — | — | — | — | — | — | unmeasured |
| Directed | pending | — | — | — | — | — | — | — | — | unmeasured |

Only compare successful matched batches with intact records. Subtract the
directed row from pefleet separately for each token column. Note repeated
instructions in both worker prompts, pefleet completion requests, the director
copying tasks, tool output returned to it and its repeated summary. Record
where repetition occurred without quoting text. The counters cannot attribute
tokens to specific phrases. Cache warming in the second batch, different
session contexts and unrecorded calls limit even a complete pair. One pair
cannot establish a general saving.

### Time spent waiting for conditions

For park cards, `state` can include `condition` with disposition, reason and expiry. A deferred park shows `others` in `waits_elsewhere` and retains its status and `needs_person`. In insights, subtract `person.parked_condition_secs` from total parked seconds for the person's share. The condition time at gates, including drafts, already counts in `others_secs`. The longest personal waits, idle time and themes exclude deferred park time.

Within `cards`, independent named waits with a history contribute `condition_secs`, `person_secs`, `unknown_secs` and `proposal_secs`. Zero counters can be absent. Intervals end at the first answer or closure and are clipped to the report period. Elapsed answer latency still includes deferred time. A park card contributes no separate named seconds. These observations are limited to the queue and retained records. Dates have exact boundaries. Other changes count when observed. Old waits have no reconstructed condition history.
