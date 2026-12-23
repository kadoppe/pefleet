# When something is in the way

How a goal gets parked and how you hear of it is in [Running a queue](OPERATING.md#when-a-goal-waits-for-a-person).

## When automatic permission review times out

A merge can wait for automatic permission review until the request expires. Nobody has declined it. The shipped landing request tells the worker to report `permission-timeout-before-start` on its human decision line only if nothing started and no approval or work is pending. A report alone releases nothing.

`inbox` shows **permTO** for this report, **dialog** for a live question and **parked** for other stops. The age is the time at this stop. **1 direct** means one goal waits for resources this goal holds, even if it needs two of them. The detail still lists indirect waits too. In `list`, compare the resources in brackets with `res:` in WAITING-ON.

1. Check the worker's terminal and command history. A live prompt needs your decision there. If a command might still start or write, including a detached job, leave the goal parked until you can establish what happened. Keep other people from using that worker during recovery.
2. If the review expired before anything started and the worker is idle, take TOKEN from its latest human decision line. Run `pefleet back-to-gate ID --idle TOKEN`. This confirms that nothing from that request can still write. pefleet also checks the current request, terminal, available transcript, processes, clean worktree and approved commit. It cannot reliably detect detached jobs or distinguish a command in the worker’s own process group from a helper. Finish open reviews and resolve comments first. If it cannot verify the stop, keep exclusion and investigate. For an older or ambiguous report, resolve the cause and use `continue` with explicit instructions once safe.
3. The goal returns to the preceding review gate and gives up its resources, including the landing slot. The command neither authorizes a merge nor answers a prompt. Fix the review route before approving again. Check the current base and scope, including any earlier instructions you need to give again. On approval the step waits for its resources and gets a fresh request. Normal merge, test and scope checks still apply. If review times out again, stop and investigate the route with the person responsible.

## Dealing with a parked goal

Look at the worker in its terminal, then choose:

| Command | What it does |
|---|---|
| `continue <id> [text]` | Resumes the same step, with extra instructions if you give any, also [from a file](REFERENCE.md#a-text-from-a-file) |
| `accept <id>` | Checks the completion conditions again. If they hold, moves on to the next step, or finishes the goal after the last one. Otherwise changes nothing |
| `reject <id> <feedback>` | Sends the goal back to an earlier work step |
| `done <id>` | Marks the whole goal as done without checking anything. Remaining steps are skipped |
| `reset <id>` | Sets the goal back to pending at its first step. The worktree and its commits stay |

If you want to read its change before you accept it, open it [in your review tool](GATES.md#a-parked-goal).

The last three can free resources that a busy worker is still using. They warn you then, see [How long resources are held](CONCEPTS.md#how-long-resources-are-held).

If the worker sits [at a dialog](OPERATING.md#a-worker-at-a-dialog), close the dialog before you use `continue`. If the last request never reached the worker, or pefleet could not confirm that it did, `continue` sends all of it again, with any feedback. Look at the worker first: if the request did arrive, the worker would do the work twice. If the worker is gone, the next round starts a new one.

**What the text can do:** it is the last word on the goal, the step, the rules and earlier feedback, but does not count over the ground rules of pefleet. There is one exception: if it asks for a push in so many words, the worker may push until its next request, also in a step without `push`. See [What a worker reads](PIPELINES.md#what-a-worker-reads).

**A text that you give to `continue` is kept until a worker has it.** If the worker is gone, the new one gets it. If the request does not arrive, the next `continue` sends the text again, so you need not repeat it. With another text, the worker gets both, the older one first. After `reject` to the same step, it stands before your new feedback. `accept` and `done` drop a text that has not arrived, because you are content with the work then. `reset` keeps it. A text that you gave with [`approve --tell`](GATES.md#approving-and-rejecting) is kept in the same way, for the step that it is for.

**"You have not said whether a person has to decide something"** as the reason means that the step comes before a [gate for questions](GATES.md#gates-for-questions), such as `design` in the `full-` pipelines, and the worker has neither written a card nor said that nothing is open. Read its result. If nothing is open, say it for the worker, and go on:

```bash
pefleet card --goal search --nothing-open
pefleet accept search
```

If something is open, use `continue` and let the worker ask. If this happens to every goal, the worker cannot run `pefleet card`: look at [its permissions](OPERATING.md#writing-a-card), which pefleet it calls (`pefleet doctor` says if there is another one in its own `PATH`, and [workers can have another `PATH`](OPERATING.md#writing-a-card)), and whether it may write into `~/.local/state/pefleet`. The worker and the daemon also need the same `XDG_STATE_HOME`.

- If the worker had a question when the goal was parked, `--nothing-open` is refused and shows it. `accept` then takes the goal to the gate, where you can answer.
- A card that somebody writes about the park takes the place of what the worker has said. Then this reason comes although the worker has said it, so look at its result.
- If you have answered a card of the goal and no agent has read that yet, the worker can neither ask nor say that nothing is open. Read it with `pefleet card --take --goal search`, and then use `continue`.

If the terminal does not answer, pefleet cannot know whether the worker is still there. `continue` then refuses and the goal stays parked, because a second agent could start beside the first one. A running goal stays as it is until the terminal answers or the goal times out. A goal that needs the worker for its next step is parked, and so is one that is about to start. Start the terminal again if it has ended.

If git does not answer a question within 60 seconds, the round goes on with the other goals. Without an answer, a step does not end, and the goal stays as it is until git answers or the goal times out. The log says `git does not answer about the work`. It says the same if `git status` fails, so run that in the worktree to see why. A check is asked again, and parks the goal if that does not help for long. A verdict from another tool waits. A gate with conditions goes to a person. A goal that is about to start is parked. A [new worker for an errand](EXTENSIONS.md#if-the-worker-is-gone) does not start. If git cannot even be killed, the round hangs.

## An agent that does not start

Some reasons pass by themselves, so pefleet tries once more before it parks the goal, in the first round after a minute. The log has a line with `there is another attempt` and the reason, and `list` says when it is due. Until then the goal stays `launching` and keeps its slot and its resources, and the other goals go on. If the daemon stops meanwhile, the next one makes the attempt. An [errand](EXTENSIONS.md#if-the-worker-is-gone) that waits for its new worker fails then. These reasons may pass:

- **The program of the agent is being replaced,** for example because Claude Code updates itself. pefleet sees that the file is another one than before the start, or that `claude --version` fails right after it.
- **The terminal took too long or gave no answer during the start.** The agent may be there all the same. If it is, pefleet uses it and starts no other one. If nobody can tell, the goal is parked, and the reason says that the agent may be running. Until then, the log and `list` say that it may still be coming. So look into the terminal before you use `reset`, which forgets about that agent.

Anything else parks the goal at once, such as a missing program, a wrong argument, a dialog, or an agent that runs and does not accept input in time. So does a terminal that does not answer when pefleet looks for a worker that the goal had before, or that was too slow to open the place of the worker, because nobody knows where the agent would be then. Remove the reason, then use `continue`.

When the goal is parked because its agent has ended or could not even be started, pefleet closes the place that it has opened for it, so that `continue` does not open a second one beside it. The log says `closed the place`, and the reason why the agent ended is in the reason of the goal. A place in which the agent may still be stays open: one where it stopped at a dialog or does not accept input, or where it may still be coming.

pefleet looks at the program that it finds in its own `PATH`. If your terminal starts another one, or if it is only a small script that starts the real one, as with some version managers, an update can go unnoticed.

## An agent that belongs to another goal

A goal uses an agent that is already there only if it is its own: it is in the place that pefleet knows from the launch or from `adopt`, or it works in the worktree of the goal. You can move a worker to another place, and it stays the worker of its goal. Without worktrees, the directory of the goal counts instead once it has had a worker. Then pefleet cannot tell its worker from an agent with the same name that another queue has started in that directory.

In Herdr and Orca, an agent with the right name can belong to somebody else: to a goal with the same ID that you have removed with `rm --keep`, or whose worker `rm` could not close, or in Herdr to a goal in another queue. pefleet types nothing into it and starts no second agent beside it. The goal is parked, and the reason names the agent, with its pane in Herdr and its process in Orca. `continue` refuses as long as the agent is there, and an errand fails.

In Rex and tmux, pefleet knows a worker only by its place, so it does not take another agent for the worker. But before it starts a new one, it looks for an agent that was started for a goal with the same ID and works in the same checkout, which is the same worktree or, without worktrees, the same repository. If there is one, the goal is parked, or the errand fails, and the reason names the agent, with its session in Rex and its pane and server in tmux. An agent in another checkout does not matter. In Rex, a shell that you have opened in the session of a removed goal counts as well, because pefleet cannot tell the two apart. Without worktrees, so does the worker of another queue, if its goal has the same ID and works in the same repository. Until you close the old one, `list` says at a gate that the worker of the goal is gone, because the goal has none of its own. In Rex, this only finds a session that still has its label `pefleet:<id>`, and in tmux only an agent on the server that the settings name now.

To close it in Rex, use `rex kill` with the session from the reason. In tmux, use `tmux -L <server> kill-pane -t <pane>`, with the pane in quotes.

See what the agent is. If nobody needs it, close it, then use `continue`. If it works for another queue, leave it alone, remove the goal and add it with another ID. Do not just rename an agent that still works in the old worktree: a new goal in the same repository gets that worktree too.

## A branch that another worktree uses

git gives a branch to only one worktree. If another one has the branch of a goal, the goal is parked with `is already used by worktree at`, or `is already checked out at` in an older git. That can be your main checkout, a worktree of your own, or one that another tool has made, as Claude Code does for subagents in `.claude/worktrees/`. `pefleet doctor` says so before the goal starts.

The reason also says what is in that worktree: uncommitted changes, and commits that are on no other branch, remote-tracking branch or tag. pefleet never changes or removes it, because somebody may still need it. You have two ways to go on:

- **If nobody needs that worktree,** remove it with the command from the reason, then use `continue`. git refuses that while there are uncommitted or untracked files, so commit or delete them first. It deletes the files that it ignores there, such as a local `.env`. The branch stays with its commits, and the goal goes on from them. In your main checkout, switch to another branch instead.
- **Otherwise, give the goal another branch:** set its `branch` [in `queue.json`](REFERENCE.md#queuejson), then use `continue`. The new branch starts where that of a new goal would, without the commits of the old one. This does not work for a goal from `adopt`.

## A worktree that is not whole

Creating a worktree, merging into it, copying a directory into it and removing it may take 30 minutes each, because a large repository or a hook can need many. All other goals wait meanwhile. After that, git is stopped with everything it has started:

- **If a new worktree was not ready,** the goal is parked with the command that took too long. Find out what it waited for, for example a `post-checkout` hook or a network disk, then use `continue`. pefleet removes what is left and begins anew, unless something is in there that would be lost.
- **If a removal was not ready,** the goal stays done, `list` says why its worktree is kept, and you get a notification.

pefleet never uses such a worktree for a goal, also if pefleet itself or the machine has stopped in the middle. If something is left in there that git would not give up, such as files that it does not track or half of a checkout, it is not deleted either, and the reason says `is no whole worktree`. See whether you need something in it, and delete the directory. For a parked goal, then use `continue`. For a done one, the next round or `clean` does the rest.

If pefleet was killed, its git can go on for a while, so wait until that has ended before you delete something.

**How a worktree is marked:** until a new one is ready, it is locked, and `git worktree list --verbose` shows `pefleet is still preparing it`. During a removal, there is a file `pefleet-unfinished` in `.git/worktrees/<name>/` of the repository.

- **If you want to keep such a worktree,** for example because you have worked in it, use `git worktree unlock PATH` and delete that file. Files that git ignores would be deleted otherwise.
- **If you give up the goal,** delete the directory, then use `git worktree unlock PATH` and `git worktree prune`. Before that, git does not give its branch to another worktree.

If git hangs in the repository that has the queue, the daemon asks a second time, then stops and tells you. It cannot know then whether a pull has brought files into the directory of the queue.

A parked worker may still finish. pefleet sends it nothing, but keeps watching. When the conditions are met, `list` says so:

```text
ID           STATUS  STEP  QUIET  WAITING-ON  NOTE
tags-schema  park    -     -      -           meets its completion conditions (check, then accept or done). Parked because: timed out (60 min, agent status: working)
```

The goal stays parked, and the goals after it stay pending, until you decide.

## A request that is too long

A request has [several layers](PIPELINES.md#what-a-worker-reads), such as the prompt of the goal, the text of the step, the rules and the feedback, and [each terminal](TERMINALS.md#terminals-and-agents) takes only so much. pefleet never shortens one. If it is too long for Herdr, nothing is sent, and the goal is parked with the size and the limit as its reason. An [errand](EXTENSIONS.md#watching-goals-that-wait) fails with that reason instead. The other terminals do not say that the size was the problem. So if a request of more than 32 KiB does not arrive, the reason names its size as a possible cause. [`pefleet preview ID`](PIPELINES.md#what-a-worker-reads) shows the parts of the request for a step and its size, so you see what makes it long. For an errand, it does not know what the watcher will find.

Keep the long part in a file that the worker can read, and let the text only name that file. Then use `continue`:

- A prompt file or a rule is read anew for each request, so just shorten it.
- The prompt of a goal that has started, the feedback and the texts of `continue` and `approve` (`instructions`) are in [`queue.json`](REFERENCE.md#queuejson). Stop the daemon before you shorten them there. A shorter text for `continue` does not take the place of the long one, but comes on top of it.

`add`, `adopt`, `change`, `approve`, `reject` and `continue` refuse a single text of more than 100,000 bytes at once. They do not add up what else will be in the request, because rules can change and feedback comes later.

## A review that does not open

`inbox` says under REVIEW what is wrong with a review that you have opened with `r`.

- **"has given no address":** the tool runs, but has not said where. The text names the file with what the tool has written. `pefleet review ID --end` ends it.
- **"has ended without a result":** the text has the last lines of what the tool has written. `pefleet doctor` says whether a program is missing that the tool needs.
- **"the process that waited for it is gone":** it was killed, or the machine was started again. A server of the tool can still run. crit has kept your comments: open the review again, finish it, and then use `crit stop` if the server stays.

## Stall detection

pefleet measures how long a running worker has been silent. It uses the newest timestamp in the **transcript**, the session file that Claude Code writes, including those of subagents. `list` shows this time under QUIET.

| Worker | Counts as a **stall** after |
|---|---|
| Idle, without a declaration | `PEFLEET_IDLE_GRACE_SECS` of silence |
| Looks busy | `PEFLEET_STALL_SECS` of silence |
| Waits for a command, idle or busy | `PEFLEET_STALL_COMMAND_SECS` of silence |
| Looks busy, and waits for an answer of the model | `PEFLEET_STALL_COMMAND_SECS` of silence |

A stalled worker gets one **nudge**, a message asking it to carry on. Each request allows a single nudge, and the message about a declaration made too early counts as one. If the worker needs a second nudge, the goal is parked. A worker that waits for an approval or an answer gets no message. See [A worker at a dialog](OPERATING.md#a-worker-at-a-dialog).

- A worker that has reached a [usage limit](OPERATING.md#when-the-agents-have-reached-their-usage-limit) has not stalled. It gets no nudge, and its goal waits until the limit is over.
- A worker counts as waiting for a command when the transcript has a tool call without a result, or a background command that has not ended, and a process started by the agent is alive. `list` then shows `waiting for a command (Bash)`, or `(in the background)`, once the silence exceeds the limit that would otherwise apply.
- pefleet cannot tell a slow command from one that never ends. `PEFLEET_STALL_COMMAND_SECS` is the limit for both.
- Another agent that the worker has started in the background counts in the same way, without a process to look for. Until it ends, a declaration does not count either.
- A server that a worker starts in the background and leaves running also counts as a running command. If such a worker then stalls, it is noticed only after `PEFLEET_STALL_COMMAND_SECS`.
- A worker can still look busy after its last reply. Its declaration counts once the transcript has been silent for `PEFLEET_IDLE_GRACE_SECS`, with no open tool call and no command in the background.
- Claude Code writes an answer of the model to the transcript late, so a long one leaves it silent. A busy worker counts as waiting for the model when the last thing in its transcript is a request without an answer. `list` then shows `waiting for the model`. If the connection hangs and Claude Code does not notice, you learn of it only after `PEFLEET_STALL_COMMAND_SECS` and a nudge, or at the timeout.
- Claude Code before 2.1.300 does not record its requests. With such a version, raise `PEFLEET_STALL_SECS` if your goals often need long answers.
- Without a transcript, QUIET shows `?`. pefleet then only notices workers that stay idle. The timeout covers a worker that looks busy but is stuck.

The timeout applies to each step, and starts again with each new request and with `continue`.

### When the machine sleeps

Workers stand still while the machine is asleep. So that time does not count for the silence of a worker, the timeout of a goal, the wait at a dialog, or the time limit of a check or another program. QUIET in `list` leaves it out too, and the log says how long it was.

- What a person takes is real time: how long a goal has waited at a gate, and `gate_again_min`. The watchers also go by the clock, so they can be due right after the machine has woken up.
- `pefleet times` and `pefleet insights` count all time, with and without sleep.
- Only a running daemon notices the sleep. If it was started after that, or if you use `tick` instead, the time counts as before.
- The daemon writes the sleep down in its next round, or when the check ends that it waits for. Until then, `list` still counts the time, and so does a `tick` beside the daemon.

## Known limits

- A goal is parked as soon as its worker asks for an approval. Claude Code in auto mode can refuse such a request by itself after a while, and the worker goes on. If it finishes, `accept` moves the goal on.
- The first agent in a repository stops at the folder trust confirmation of Claude Code, and the goal is parked. Its reason says so. In our runs, confirming it once covered all later worktrees of that repository.
- The only review tool that pefleet comes with is the one for [crit](GATES.md#crit).
- Nobody is reminded about a goal that has waited for a person for a long time, except by `wait --timeout-min`, and there is no limit to that wait.
- `wait` learns from the log. If pefleet is killed in the moment between a change of the queue and its line in the log, `wait` does not report that change. The goals that wait for a person are in its event `timeout` and in `list` all the same.
- A goal that started at a reached step does not get later changes or rejections of the goal it builds on.
- Merge conflicts between earlier goals are left to a person.
- A goal parked in `suite` or `land` keeps other goals from running all tests and from landing, unless `PEFLEET_PARK_HOLDS=0` or `suite` has another place. With [`gate_again_min`](PIPELINES.md#back-to-the-gate), a goal that a check has parked in `land` does so only for some minutes. Goals for different repositories in one queue wait for each other there too.
- `land` stops if the trunk is checked out in a worktree other than the main checkout.
- A worker that wants to can open a gate, for example with `pefleet approve`, or by moving the trunk, with which [`gate/docs` and `gate/small`](GATES.md#shipped-conditions) compare. Nothing here stops an agent that works against you.
- If a gate opens by itself just before you type `approve`, and the next step is a gate too, you approve that one. The answer of `approve` names the gate.
- That a goal has no branch to land on comes up only after the approval.
- If `trunk/land` is cut off while git updates your checkout, for example by `PEFLEET_EXTENSION_TIMEOUT_SECS` in a very large repository, some files can be new while the branch is not. They look like changes of yours. `git status` shows them. Restore them, remove `.git/index.lock` if it was left behind, and use `accept`.
- All rounds stop while a setup command, a condition or a watcher runs. If a check has ended meanwhile, its answer waits for them. Once the watchers of a round have taken longer than `PEFLEET_TICK_SECS`, the goals that are left wait for the next round.
- Nobody is told when the watchers for GitHub cannot ask it for a long time, or when a check never finishes. See [Shipped watchers](EXTENSIONS.md#shipped-watchers).
- There is no limit to the number of errands of a goal. While a conflict waits for your decision, each new commit on the base leads to another errand, and a worker that keeps pushing fixes that do not work gets one for each push. An approval does not end this, but `clean` does.
- A file that you leave uncommitted in a worktree counts against the worker's errand, as it does in a step.
- pefleet cannot see that you are typing in the terminal of a worker at a watched gate. An errand can arrive in the middle.
- What you leave in the input line of a worker is sent together with the next request. In tmux, the log has a warning when that happens. In Orca, the request is not sent.
- In tmux and Orca, a worker whose state nobody knows is treated as if it were waiting for an approval or an answer, even if there is no dialog. You are notified, and the goal is parked if that lasts.
- In tmux, a worker also counts as gone if the socket of the server was deleted, or if the server has been hanging for a long time. Look for the old worker before you use `continue` if you did not expect it to be gone. If its goal is merged, the next round removes its worktree.
- With `PEFLEET_ERRAND_NEW_WORKER=1`, an errand can start a second worker in such a moment, while the old one still runs in the same worktree. Nobody looks first, as you do before `continue`. The notification names the goal. The same goes for an agent that you have started there yourself: pefleet sees only what it has not committed yet.
- `adopt` cannot see whether the agent has something in its input line, or has started another agent in the background.
- If an agent that was taken over was started in another directory, its transcript is not found. Stalls are then noticed as described for workers without a transcript, and `review/ran` cannot pass.
- Without worktrees, `clean` has nothing to remove, so a done goal is watched until `rm` or until its worker is gone.
- Goals that were squashed, rebased or split into several pull requests are not recognised as merged. They stay until `clean`, unless a [follower has opened their gate](OPERATING.md#gates-that-open-after-the-merge). So does a goal with `--base pefleet/other` if both were merged to `main`, because its target is the branch of the other one.
- If the terminal of a merged goal does not answer, nothing of the goal is removed, because its worker may still be at work in the worktree. The next rounds try again, and `run` goes on until then. `clean` refuses too. If that terminal never comes back, `pefleet rm ID` takes the goal out of the queue all the same. The worktree and the branch stay, and so does the worker if it still runs.
- If you reset a goal while its worktree is being deleted, and it starts again before that has ended, its worker can lose the directory. Wait until `clean` is done.
- The same can happen if you use `done` and then `rm` while a goal is just being started: its setup command or its new worker can lose the directory, and a worker whose place pefleet did not know yet goes on. Wait until the goal has started, or see whether an agent is left.
- Cleaning up closes the place of an idle worker also if a command that it has started in the background still runs there.
- Cleaning up also removes a worktree with a merge or a cherry-pick that was begun and has changed no file.
- If the repository of a goal is gone or git fails there, `run` goes on, and the log says so. Use `rm` if it does not come back.
- git does not remove a worktree with initialised submodules, so `clean` and the rounds cannot either. You get a notification for each such goal, and the daemon goes on until it is gone. Use `rm`, which closes the worker and says how to remove the worktree yourself, or set `PEFLEET_TIDY=0`.
- All rounds stop while git deletes a large worktree.
- A command that never ends looks the same as a slow one.
- `orchestrate` knows a session by its name alone. Two projects in directories of the same name need a setting.
- If you call `orchestrate` twice within a few seconds, the second call may not see the first session yet. Then there are two sessions, or two processes in the one that was resumed, which can lose messages. Close one of them.
- `orchestrate` resumes only a session that was started in the directory where it would start one now. With `PEFLEET_HOME`, or outside of a repository, that is the current directory.
- With `PEFLEET_TRANSCRIPT=0`, `orchestrate` does not find a session that has ended, and starts a new one.

The end of [docs/PATTERN.md](PATTERN.md) has more on these.
