# Gates

How to put a gate into a pipeline is in [Steps, pipelines and landing](PIPELINES.md#steps-and-gates).

## Approving and rejecting

Read the [decision and evidence](OPERATING.md#writing-a-card) and REPLIES in `inbox`. A required review can come before approval. Saving a [written reply](OPERATING.md#yes-and-no-at-a-gate) leaves an ordinary gate closed until the operator acts. A clear decision needs no second confirmation in chat. At a gate for questions, it sends the answers back to the worker.

```bash
# Go on to the next step
pefleet approve search

# The same, and tell the worker something for its next step
pefleet approve search --tell "Yes, but leave the old index alone"

# Go back to the work step before the gate
pefleet reject search "Include tags in the search"

# Go back to a step you name
pefleet reject search "Compare the options again" --to design

# Read the feedback from a file, or from standard input
pefleet reject search --prompt-file review.txt
pefleet reject search - < review.txt
```

- Both commands only change the queue. The next round gives the work to the worker, so you can run them while the daemon is running.
- **With `--tell`, the gate opens at once,** and the text becomes a part of the request for the next step that has a worker. If another gate comes before that step, the text waits until that one has opened too. The answer names the step. If no such step follows, nobody would read the text, so pefleet refuses and approves nothing.
- The text stands [near the end of the request](PIPELINES.md#what-a-worker-reads), as additional instructions, and counts over the goal, the step, the rules and feedback. It can also allow a push in a step without `push`, if it says so in so many words, but only [for this request](PIPELINES.md#what-a-worker-reads). Feedback from `reject` cannot.
- The text is no condition, and nothing checks whether the worker has followed it. If you want to see the result before the goal goes on, use `reject`.
- **Before a step that [lands the work](PIPELINES.md#landing-on-the-trunk), use `reject --to impl` if the code has to change.** With `--tell`, the worker would make the change while it lands, and `trunk/land` then parks the goal so that you look again. Until you have, no other goal lands.
- `--prompt-file FILE` takes the text [from a file](REFERENCE.md#a-text-from-a-file).
- The text is kept until a worker has it, and not for one that takes over from that worker later. It is like [that of `continue`](TROUBLESHOOTING.md#dealing-with-a-parked-goal) in this. If you reject the goal before that, it stays for its step, and the next approval says so.
- The feedback is saved in the queue and goes into the next request to the worker.
- A rejection leaves the files and commits alone. The worker addresses the feedback on top of its earlier work.
- If the work was [split into several branches](PIPELINES.md#a-split-goal-that-goes-back), it goes on on the branch of the goal, and the others stay.
- The goal goes through all steps after that point again, including the gates.
- `reject` also works on a parked goal. Without `--to` it goes back to the work step before the current one.
- To let a goal rest at its gate without its watchers, for example while the reviewer is away, [pause](OPERATING.md#pausing-a-goal-at-its-gate) it with `pefleet pause ID`. It keeps its place, and both commands work on it as before.

### Having something small changed

`pefleet reject ID "..."` without `--to`, or `n` in [`inbox`](OPERATING.md#yes-and-no-at-a-gate), does not begin the goal again. It goes back to the last work step before the gate and no further, so a design and its reviews are not repeated. What runs again is what has to look at the new commit:

| Pipeline | At the gate | It goes back to | Checks that run again |
|---|---|---|---|
| `full-trunk`, `quick-trunk` | `await-review` | `suite` | `suite/ran`, so all tests |
| `full-pr` | `await-review` | `verify` | `split/check` and `github/pr`, and `github/screenshots` as a warning |
| `quick-pr` | `await-review` | `pr` | `github/pr` |

- The worker gets the request of that step with your text. Say exactly what has to change, and that nothing else should.
- The reviews of `impl` do not run again, so nobody but you looks at the new commit itself. For more than something small, or if the approach is wrong, name the step with `--to`, such as `--to impl`. Then all steps from there on run again.
- In a pipeline of your own, look at which step comes right before the gate. If that is a long one, a small change costs all of it.
- If you do not want to see the change before the goal goes on, `approve --tell` is enough.

## Asking the worker something

`reject` tells the worker that its step was rejected, so a question in it can be taken for an order. To only ask, use `ask`:

```bash
# The worker answers with its reasons, and changes nothing
pefleet ask search "Why is the old index kept?"

# The question from a file, or from standard input
pefleet ask search --prompt-file question.md

# Read what was asked and answered at this gate
pefleet ask search
```

In [`inbox`](OPERATING.md#answering), `?` does the same, and the answer is in the text of the goal, below YOU ASKED. You get a notification when it is there.

The goal stays at its gate. The worker gets an [errand](EXTENSIONS.md#watching-goals-that-wait) that only reads: it is told to look at its work again, and to answer first in one to three sentences with the reason. It adds more only if the answer would be wrong or misleading without it, such as what it does not know. If something should change, it says so and does not do it. If the question is a choice that you would have to live with, it is told not to choose or recommend, also if you tell it to decide, but to say in one sentence that you have to decide and on what it depends, with one line for each option. The answer is what the worker says, and nobody has checked it.

- **pefleet does not guess whether a text is a question.** What you send with `ask` is one, and what you send with `reject` is an order.
- **The daemon sends the question,** in the next round with room for it: `PEFLEET_MAX_ERRANDS` counts it too. `list` and `inbox` say how far it is.
- **Until the worker has the question,** you can approve and reject as always, and the question goes away with that. In `inbox`, take it back with `u` first, or wait for the next round. Once the worker has it, `approve` and `y` are refused until it has answered, and `reject` cancels the errand.
- **One question at a time for each goal.** The answers stay until the goal leaves the gate. No later step gets them. If one leads to a change, say so with `reject` or `approve --tell`.
- **If the worker is gone,** the command says so. With `PEFLEET_ERRAND_NEW_WORKER=1`, [a new one starts](EXTENSIONS.md#if-the-worker-is-gone) and reads the goal, its notes and the work, unless there are uncommitted changes. It did not do the work itself, so it can only say what it finds.
- **If there is no answer,** you are notified with the reason, and nothing is tried again until somebody asks again. If the worker is only busy, or the terminal or git gives no answer, the next rounds try again until the timeout of the goal.
- **pefleet does not prevent a commit,** but it notices one: if the branch has moved when the errand ends, you are notified. It can be a commit of yours.
- **The card stays as it is,** and so does what your yes is for.
- A worker without [the permission for `pefleet card`](OPERATING.md#writing-a-card) can stop at a dialog, because it hands in its answer with `pefleet card --goal ID --answer FILE`. An answer has at most 4,000 characters, and so has a question. Write no secrets into them: the question is also in the queue and in the log.
- Not for a parked goal: there, `continue` with a text reaches the worker. And a worker cannot ask.

## Finishing without a pull request

Suppose another repository has all the changes, or you closed the drafts because the work was done another way. At `split`, `pr` or `verify` in `full-pr`, or `pr` in `quick-pr`, the worker can explain why and give links. An empty branch alone changes nothing. A goal to repair a specific PR with `--pr` cannot use this option.

The goal waits at `finish-without-pr` at the same position. In `pefleet inbox`, read the reason, check the links yourself and look at the remaining work. **Yes ends the goal and waives that work**, including any remaining manual verification and ordinary PR review. It releases goals waiting for completion. It grants no permission to merge, push or close anything. No sends your feedback to the same step. The worker needs fresh approval to propose this again.

Only inbox can answer. Automatic approvals, `approve`, `reject` and external verdicts cannot decide this question. Changes to the local evidence, including the goal branch, split branch tips, worktree or listed files, invalidate the proposal. If git cannot answer, try again when it can. Remote status is not checked.

The offer requires the [pipeline's opt-in](PIPELINES.md), a clean worktree, and a final gate without required review, automatic approval or a resource hold. Existing queued steps keep their settings. Use an updated daemon and commands together. Older versions do not understand this stop.

## Gates for questions

A design can leave something open that only you can decide. A gate with `only_if_asked` stops the goal for that, and only for that:

```json
{ "name": "decisions", "type": "gate", "only_if_asked": true, "note": "answer what the design leaves open. The design: {{state}}/design.md" }
```

`full-pr` and `full-trunk` have it after the step `design`. The worker of the step before the gate does one of two things before it declares completion:

| The worker | The goal |
|---|---|
| writes [a card](OPERATING.md#writing-a-card) with its questions, each with a number and a recommendation | stops at the gate |
| says that nothing is open, with `pefleet card --goal ID --nothing-open` | goes past the gate to the next step |
| does neither | stays at its step. The worker is told once, and after that the goal is [parked](TROUBLESHOOTING.md#dealing-with-a-parked-goal) |

**To answer,** use [`inbox`](OPERATING.md#yes-and-no-at-a-gate): `y` takes all recommendations, and `a` sends a text, such as `2: keep the old format`. What you do not mention is as the worker has recommended. `approve` and `reject` do the same. After a text, the worker puts your answers into its result. If nothing is open then, the goal goes on without stopping there again. If your answer raises a new question, it asks once more.

- **The request says what is worth a question:** what the goal does not settle and what would be expensive to guess wrong. Everything else the worker decides, and says so in its result. If your workers ask too much or too little, say so in a [rule](PIPELINES.md#prompt-files-and-rules) for that step.
- **Nobody checks whether the worker is right that nothing is open.** You see its decisions at the next gate. If you want to read every design, use a gate without this key.
- **If the goal is parked after the worker has asked,** the questions stay. `pefleet accept` takes the goal to the gate, where you can answer them.
- **`--nothing-open` counts for one turn of the step.** After a rejection, the worker has to say it again. A damaged file counts like none.
- A gate that was passed in this way counts as reached for goals that wait for it with [`--after`](CONCEPTS.md#dependencies-and-resources). Nobody has approved it, so `pefleet opened` does not list it.
- **With `ask-person`,** the goal stops there in any case, and the gate is one like the others: the worker writes a card for it, and a text from you is a rejection. `PEFLEET_APPROVE_IF=0` changes nothing, because the gate has no conditions.
- An answer with a text is a rejection for pefleet. So if a later gate of the goal has [conditions](#gates-that-open-by-themselves), they leave the decision to you.
- To ask the worker back before you answer, use [`ask`, or `?` in `inbox`](#asking-the-worker-something). The goal stays at the gate, and the worker does not touch its result.
- A [follower](OPERATING.md#who-has-the-next-move) is not asked about such a gate: the next move is always yours.
- **Workers that are shut in** need to write into `~/.local/state/pefleet`, or below `XDG_STATE_HOME`. Otherwise they can do neither, and each goal is parked after this step.

## Gates that open by themselves

A gate can name **conditions**, programs that look at the result in your place. If all of them agree, pefleet opens the gate and the goal goes on without you. In every other case it waits for you as usual. No shipped pipeline does this. There is a second way, which needs nothing in the gate: one that opens [after the merge](OPERATING.md#gates-that-open-after-the-merge) of the pull requests. Switching off and looking back, as described below, is the same for both.

**First, what can go wrong.** Nobody reads what passes such a gate, and with `trunk/land` after it, the work is on your branch when you wake up.

- **A program cannot know whether a change is right.** A document can say something wrong. One line can switch off a login. A small change can remove the assertion that would have noticed a mistake.
- **The shipped conditions look at the result, and not at the commits on the way to it.** If the worker commits a password and removes it again, it is still in the history that lands.
- **Some documents are instructions.** Agents follow `CLAUDE.md`, prompts and everything that these name, and some programs read Markdown files or have them built in. pefleet knows only the usual names. You have to name the others in `PEFLEET_GATE_PROTECTED`.
- **What a worker says is no evidence.** That all tests passed, or that users have to do nothing, is its own word. `suite/ran` only looks for a note of the worker. If it matters, let a [check](EXTENSIONS.md#checks) of your own run the tests in the step before the gate.
- **This is no protection against a hostile agent.** Nothing confines a worker, not even [`PEFLEET_SANDBOX`](REFERENCE.md#trying-things-in-a-sandbox). One without permission checks can run `pefleet approve`, write a verdict, or change `queue.json` and the conditions. What this does is keep the normal work of a worker, such as edits, commits and merges, from opening a gate that should stay shut.

**To switch it on,** name the conditions in the gate. For example, copy `quick-trunk.json` to `.pefleet/pipelines/` and change its gate, to let documents land while code waits for you:

```json
{ "name": "await-review", "type": "gate", "note": "review the changes", "approve_if": ["gate/docs"] }
```

Name the documents that agents and programs follow in `pefleet.conf`, and restart the daemon:

```bash
PEFLEET_GATE_PROTECTED='^(prompts|rules)/|(^|/)(skills|commands|agents)/|^CONTRIBUTING\.md$'
```

The gate is the only place to switch it on. Goals get a copy of their steps from `add`, so those in the queue stay as they are. Put the gate right before the step that lands. If there is another work step in between, nobody looks at what that one does. In the `-pr` pipelines, an opening merges nothing: the goal is done, goals that wait for it with `--after` start, and the pull request still waits for you.

### Shipped conditions

| Condition | Agrees if | Settings |
|---|---|---|
| `gate/docs` | only documents have changed, none of them is protected, and none can be run as a program | `PEFLEET_GATE_DOCS`: regular expression for the paths of documents. By default `\.(md\|markdown\|rst\|adoc)$` |
| `gate/small` | at most 50 lines were added and deleted, taken together, no new line has more than 500 characters, and no changed file is protected | `PEFLEET_GATE_LINES`: another number. `PEFLEET_GATE_PROTECTED` is required here |

- **`PEFLEET_GATE_PROTECTED`** is an extended regular expression for paths. Upper and lower case are the same, except for letters such as `Ä`. Use it also for what is dangerous in your project, such as `(^|/)(Cargo\.(toml|lock)|package(-lock)?\.json|Makefile)$|^(migrations|src/login)/`. Always protected are `CLAUDE.md`, `AGENTS.md`, `GEMINI.md` and `SKILL.md`, also as `CLAUDE.local.md` and the like, and every path with a name in it that begins with a dot, such as `.github/`. If one of these is a link, name the file behind it too.
- Both compare the commit at the gate with the place where it has left `{{target}}`, so a merge of the trunk does not count as a change of the goal. If the branch that your `{{target}}` tracks (or that of `origin`, if it tracks none), or the one in `PEFLEET_BASE`, has the same name and more of the goal's commits, they take that one. What is already there lands too, and they do not count it. Branches of other remotes, such as a fork, do not matter.
- Both leave it to you if lines do not show the change: binary files, files in Git LFS, links, submodules, a changed mode, and names with unusual characters. Also if the goal started from work that is not on `{{target}}` yet.
- To try one on a goal that is at a gate, use `pefleet extension run gate/docs --goal ID`. It words the answer as for a check.

### Conditions of your own

A condition is an executable file below `$PEFLEET_HOME/extensions/gate/`, and its name in `approve_if` begins with `gate/`. No other extension is accepted there, because the `0` of a check does not mean that nobody has to look. It is run and limited in time like a check, and gets [the same variables](EXTENSIONS.md#variables). `PEFLEET_STEP` is the gate, and `PEFLEET_STEP_COMMIT` the commit to judge.

| Exit code | Meaning |
|---|---|
| `0` | It agrees. The first line of the output says why, for the log |
| `20` | A person decides. The first line says why |
| Any other, or too slow | A person decides too. The worker never hears of it, also not with `10` |

```bash
#!/usr/bin/env bash
# .pefleet/extensions/gate/nothing-to-do: the changelog must not ask users to do something
# Without this variable and --text, the repository of the worker could hide a change.
export GIT_NO_REPLACE_OBJECTS=1
changes=$(git diff-tree -p --text --no-textconv "$PEFLEET_GOAL_BASE" "$PEFLEET_STEP_COMMIT" -- changelog.d) || exit 1
if grep -q '^+.*What you have to do' <<<"$changes"; then echo "users have to do something"; exit 20; fi
echo "the changelog asks for nothing"
```

For a longer one, read [the example `gate/docs`](../examples/extensions/gate/docs), which decides the same as the shipped condition. The one above is only useful as a veto next to another one, as in `["gate/small", "gate/nothing-to-do"]`: a worker can forget to write it down.

- **Never run or trust what the worker controls:** scripts, hooks and configuration in the worktree, its Makefile, files in `PEFLEET_GOAL_STATE`, the transcript. Look at commits and not at files.
- They are asked in the order of the list, and the first that does not agree ends it. For "one or the other", write a condition that calls both. `$PEFLEET_DIR` is the directory with what comes with pefleet:

  ```bash
  #!/usr/bin/env bash
  # .pefleet/extensions/gate/docs-or-small
  if said=$("$PEFLEET_DIR/extensions/gate/docs"); then echo "$said"; exit 0; fi
  exec "$PEFLEET_DIR/extensions/gate/small"
  ```

- A condition must change nothing. If there are uncommitted changes afterwards, or the branch has moved, the gate stays shut.
- `$PEFLEET_DIR/extensions/changes/list` prints the changed files as the shipped conditions see them, and `changes/protected` picks the protected ones out of a list of paths. Their first lines say more.

### When they are asked

Once, in the round in which the goal arrives. If CI is still running then, the gate does not open later by itself. All rounds wait meanwhile. The conditions are not asked at all, and you decide, if:

- you have switched them off, see below,
- the goal has been rejected before, at any gate,
- a check has left a warning,
- nobody knows the commit, for example because the goal has no branch of its own,
- you have used `adopt` to bring the goal to this gate. Later gates of the goal are asked.

If the daemon ends while they are asked, you decide as well. `approve`, `reject` and `done` work at any time, also in this moment, and then the answers no longer count.

### Switching it off

| For | Use |
|---|---|
| One goal | `add --ask-person`, `adopt --ask-person`, or later `pefleet ask-person <id>` |
| All goals in the queue, at once | `pefleet ask-person --all`. The daemon can go on running |
| Everything, also goals to come | `PEFLEET_APPROVE_IF=0` in `pefleet.conf`. Restart the daemon |

`ask-person` applies to all gates that the goal has still to reach, also to [those for questions](#gates-for-questions), and there is no way back. It does not stop a goal that has passed its gate already, but says so. Use `done` to keep that from landing. A [verdict from another tool](#gate-verdicts-from-other-tools) still counts, because that is how some people answer.

### What has opened

You get **no notification** for a gate that opened, because a notification means that you are needed. If you use this, look at `opened` from time to time:

```text
$ pefleet opened --since 12h
2026-12-14 02:10  help-typo (done)
  await-review (gate/docs: 3 lines in 1 document)
  git diff 5fe98feb31...3f2a9c1b7e
```

It also has goals that you have removed or reset since. Without `--since`, it shows all, and `--since` also takes `2d` or a local time such as `"2026-12-13 22:00"`. The command in the last line shows the work of the goal, and also what came in if the worker merged the trunk before the gate.

`--json` prints one object per line, with `goal`, `status` (that of now, or `removed`), `gate`, `at` (seconds since 1970), `source` (the names of the conditions, or that of the follower), `said`, `commit`, `base` and `repo`. The last four can be `null`.

If conditions did not agree, the notification, the log and `list` say why.

## Reviewing in a tool of your own

`d` in [`pefleet inbox`](OPERATING.md#everything-that-needs-you-in-one-place) shows the change of a goal, but you cannot comment on a line there. If you name a review tool in `pefleet.conf`, `r` opens the goal in it, and your comments go back to the worker:

```bash
PEFLEET_REVIEW_TOOL=review/crit
```

A project cannot set this, because it is your choice. Without it, there is no `r`, and nothing else changes.

- **When you finish with comments, the goal is rejected,** and the worker gets them, together with those that have waited. Until the next round applies it, `u` in `inbox` takes it back.
- **When you finish without comments, nothing is approved.** `inbox` asks whether you want to, and `y` does it as always. That also counts if you have pressed "Approve" in the tool.
- If you end the tool in another way, nothing is passed on, and the goal stays at the gate.
- **Only one review of the same thing is open at a time.** `r` again shows the address of the one that is open. It goes on if you close `inbox`, and is ended when the goal leaves the gate.
- **If the work changes during the review,** `inbox` says that the review is about older work, and `r` offers to open it anew. Your comments are then not sent by themselves.
- **Comments that were not sent wait for you,** and `inbox` says why. `n` sends them, with a text of yours if you want to add one. If you have finished several reviews of the same commit, only the comments of the last one count. `pefleet approve` and `pefleet reject` do not send them, and say so. If a review ends when you have just given an answer, `inbox` says that its comments are not in it, and `u` takes the answer back.
- If the goal was [split](PIPELINES.md#shipped-pipelines-and-checks), `r` asks which part you want to review. The comments on the parts wait until you press `n`, so that you can finish all of them first.

Without `inbox`, use `pefleet review search`. It prints the address of the review, or opens the tool in your terminal. `--part` chooses a part, `--base REF` compares with another commit than the one at which the branch has left its target, `--again` ends an open review and opens another one, `--wait` stays until it ends, and `--end` ends it. A tool in a terminal can only be ended there. An agent that looks after your queue can open a review for you. A worker cannot.

### Which gates offer it

| Gate | What `r` opens |
|---|---|
| A [quick decision](PIPELINES.md#quick-decisions) | Nothing. Whoever wrote the gate has said that a look is not needed |
| One [for questions](#gates-for-questions) | The files that the last work step had to write (`artifacts` in `done_when`), such as the design |
| One that follows an earlier gate for a person without a work step in between | Nothing. You have seen this work there. A gate that can open by itself, or is a quick decision, does not count as an earlier one |
| Any other | What the goal has changed since its branch left its target. If there is no such change, the files |

`pefleet review ID` opens a review at every gate.

### A parked goal

A goal can be parked with its work finished, for example because a check did not find its pull request. Then `r` in
`inbox` and `pefleet review ID` open it too, and show what its branch has that its target does not have. A parked goal
that has committed nothing of its own offers no review, and never shows files.

- **When you finish with comments, the goal goes back at once,** to the work step before the one in which it is parked,
  as `pefleet reject` without `--to` sends it. A goal parked in its first work step goes back to that one. This needs no
  daemon, so `u` cannot take it back. If the work has changed during the review, or another review of it is open, the
  comments wait, and `n` in `inbox` sends them.
- **When you finish without comments, nothing is accepted.** Once you have finished a review of the goal, `y` in `inbox`
  accepts it as [`pefleet accept`](TROUBLESHOOTING.md#dealing-with-a-parked-goal) does, with its conditions and checks, and
  `n` sends it back. Before that, `y` and `n` answer its card, if it has one. Its other keys stay those of the card.
  `inbox` waits for `accept` meanwhile, also for its checks. `pefleet accept` says if comments are left that nobody gets.

### Gates that need a review

`y` and `pefleet approve` also open a gate if you have not looked at the change at all. If you want that only a finished review opens it, say so in one place or in both:

| Where | What it does |
|---|---|
| `"needs_review": true` at a gate of a [pipeline](PIPELINES.md) | This gate needs a review |
| `PEFLEET_NEEDS_REVIEW=1` in `pefleet.conf` | All gates need one at which you look at a change, also those of goals that are in the queue already. Restart the daemon. A project cannot set this |
| `"needs_review": false` at a gate | This gate needs none, whatever the setting says |

The setting leaves out [quick decisions](PIPELINES.md#quick-decisions), [gates for questions](#gates-for-questions), and a gate after another one at which you have seen the same work. One with `"needs_review": false` is no such gate. A gate cannot have `needs_review` together with `quick_decision`, `only_if_asked` or `approve_if`.

At such a gate:

- **`y` in `inbox` opens the missing review** or offers the comparison below. After review it asks for approval. Finishing a review still approves nothing by itself.
- **`pefleet approve` is refused,** and says why and what to do.
- **The review counts only for the commit you saw at this stop.** If the branch has moved since, review the new commit.
- **It must have no comments that wait.** Send them back with `n`, or open the same review again and finish it without any. The refusal names the part or the base of that one.
- For a split goal, review the whole, or each of its parts. If the branch of the goal has got more since the split than the parts have, only the whole counts. A review with `--base` counts only if pefleet does not know with what to compare the branch, for example because the goal began at a tag.
- **You can reject from everywhere,** as always.
- **A goal that has changed nothing needs no review,** and neither does one whose branch is merged or gone.
- **[Conditions](#gates-that-open-by-themselves) do not open it.** With the setting, gates with `approve_if` wait for you, unless they have `"needs_review": false`. If a [follower](OPERATING.md#gates-that-open-after-the-merge) says that everything is merged, the gate still opens, because whoever has merged it has decided about it.
- **A [verdict](#gate-verdicts-from-other-tools) of another program is the review** if it names its `source` and the `commit`. Otherwise it is ignored.

If you are in a hurry, go on without the review:

```bash
pefleet approve search --without-review
```

The log then says `approved 3/4 await-review without a review at 3f2a9c1`, and the goal keeps `"without_review": true` in its `approvals`. After a review, they have its tool and commit in `reviewed`.

This is against a slip, yours or that of the agent that looks after your queue. It does not stop a worker that wants to get around it. `pefleet done` asks for no review either, but says that the gate needed one. If `PEFLEET_REVIEW_TOOL` is empty, the rule stays on, and `doctor` warns you.

### When the base was merged during review

Keep `pefleet inbox` visible, or run `pefleet review ID --wait` beside a browser review. Both check the branch about every five seconds while the review is open. The warning appears there, outside the review tool. A move just before you finish may only show up afterwards. A foreground tool has the terminal to itself. Your drafts stay open until you finish or ask to reopen the review.

After you finish the whole change without comments, look for **y compares** in REVIEW at a gate requiring review. This also works if you started with `pefleet review ID`. Press `y` to see the old and new ranges, the files changed on the base and any differences in the goal's changes. Scroll with `j` and `k`. When the changes match, Enter finishes a separate review of the new commit in `inbox`. Esc cancels. You still have to approve the new commit separately. A card about old work still needs attention.

This takes a direct merge of the local target into the reviewed commit. For each path changed by the goal, both sides must match in contents and mode. Even an edit elsewhere in the same file can require another look. Changes in other files on the base can still affect behavior. If anything differs or cannot be verified, use `r` to review the current work. This includes a remote merge that the local target cannot yet confirm.

The comparison needs a new whole review from pefleet using the default base, with no open reviews, pending answers, outstanding comments or active errand. `split/parts` must report no parts left to review. A script that writes verdicts independently supplies no review record. A verdict without a commit cannot use a comparison to open the gate.

### crit

`review/crit` is for [crit](https://crit.md), which shows a change in your browser and takes comments on its lines. It comes with pefleet, and was written for crit 0.25.1.

- crit shows all files that have changed, also those that your configuration of crit ignores, because the worker could have changed the one in the worktree.
- Closing the tab of the browser ends nothing. Open the address again, or use `pefleet review ID --end`.
- crit keeps comments that you have not finished, and shows them when you open a review of the same commits again.
- After rework, `review/crit` carries your viewed marks into a new review of the goal. It keeps a mark only if the path, contents and mode on both sides of the diff are the same. The count is in the review's `err` file under `$PEFLEET_HOME/reviews/`. If crit has removed the last review or neither `sha256sum` nor `shasum` is available, the review opens without those marks. An existing review keeps its own marks.

#### Answers from the last review

When you ask a question in crit, the worker gets a key beside it and a JSON example at the end of the feedback. The worker can leave answers in `crit-answers.json` in the goal directory. [The worker rule](../examples/crit-answers.md) explains the format. No extra script is needed. Use only a local review that you trust. The worker can choose which comments to answer.

On opening the next review, `review/crit` replies as **pefleet worker**. It leaves the thread open. When you finish, a thread that still ends with that exact answer requires no more work. Reply again to send it back. Other open comments still count. You still approve in pefleet.

- Reopen the same review to keep the original threads. For a new tip descended from the old tip with the same default base, the extension copies only the questions with answers into a fresh review. It keeps the location when both sides of the file change still match. Otherwise look for the previous location in a general comment. The copies have their own replies from then on.
- An existing destination keeps its own comments. A different base or part gets no copies. A review of files needs the same paths, contents and session. Old answer files expire on completion even at the same commit.
- Look in the review's `err` file if a reply is missing. A changed question, an ambiguous match or an unavailable session can prevent delivery. The extension checks what crit saved. If it cannot verify an answer, the comment can come back as feedback. If Git or the record of a delivery is temporarily unavailable, the review can end without a result. Reopen it when both are available. A saved reply says nothing about whether someone read it.

#### With a story

crit can show the same changes as a story: in chapters by subject, with a short introduction. [examples/crit-story.md](../examples/crit-story.md) is a rule that lets the worker write one before the goal comes to the gate. Add it to the [rules](PIPELINES.md#prompt-files-and-rules) of the last work step before the gate, and to those of the gate itself, for [errands](EXTENSIONS.md#watching-goals-that-wait). For `quick-trunk` and `full-trunk`:

```bash
mkdir -p .pefleet/rules
cat path/to/crit-story.md >> .pefleet/rules/suite.md
cat path/to/crit-story.md >> .pefleet/rules/await-review.md
```

In `quick-pr` the last step is `pr`, and in `full-pr` it is `verify`. The rule counts from the next request on, also for goals that are in the queue already. The worker needs crit in its `PATH`, and the goal a branch that it is meant for. Without one, pefleet cannot fill in the rule, and does not send the request. Then open the review as before. `review/crit` gives the story to crit.

- **A story is only shown with the commits that it is about.** The worker puts it into `crit-story/` in the directory of the goal, under the names of both commits. If the branch has another commit by then, or you compare with another one by `--base`, the review opens without it. After a rejection or an errand, the worker writes a new one.
- If crit does not take the story, the review opens without it. The reason is in the file `err` of the review, below `$PEFLEET_HOME/reviews/`.
- **It is the worker that explains its own work here.** Read it as that, and not as a review. It can leave out changed lines, but crit then shows them under "Support". Changes without lines, such as binary files, new names and other modes, are in no story. They are in crit's view of the whole diff.
- Comments work as without a story.

`crit story` can also have one written when you ask for it, by the program in its setting `agent_cmd`. You wait for that, and pay another agent for reading the change, which does not know what was decided on the way. It is the better choice if you want to hear it from somebody who has not written the code. `review/crit` would put the story of the worker in its place, so delete that file first.

### Reviewing in tuicr

Set `PEFLEET_REVIEW_TOOL=review/tuicr` in `pefleet.conf` and put [tuicr](https://github.com/agavra/tuicr) on your
`PATH`. In `inbox`, press `r` to review two commits in the goal's Git worktree. This needs your terminal. It cannot
show a list of files alone or a checkout shared with jj. Check whether `.tuicrignore` hides any changes you need to see.
Stay on the comparison that pefleet opened. The adapter checks the seven-digit commit IDs in an export against
the requested range. Those IDs can collide, and a review without comments has no export to check.

Write comments in tuicr and use `:wq` to save and export them, or `y` to export. **Read the whole preview** before
typing `send` and pressing Enter. It goes into the worker's request, including any earlier drafts in the session.
Use this only where you trust everyone who can write to that session. A location like `src/main.rs:~7` refers to
the old side. If you leave without comments, type `finish` to tell pefleet you are done. That approves nothing.

Press Enter alone to cancel. Cancelling leaves whatever tuicr saved in place. Quitting with unexported comments
gives no result. Reopen the review and export them if you meant to send them. The adapter expects the exit summary
and default local Markdown of tuicr 0.31.0. If it cannot match the export to the summary, check your version and
export settings. It sends nothing in that case.

### Connecting another tool

A review tool is an [extension](EXTENSIONS.md) that you put into `.pefleet/extensions/`. pefleet starts it once for each review, in the worktree of the goal, and it runs as long as the review does. It gets these variables, besides [those that every check gets](EXTENSIONS.md#variables):

| Variable | Content |
|---|---|
| `PEFLEET_SHOW_FROM`, `PEFLEET_SHOW_TO` | Two commits with their full names. Show what has changed between them. Empty if files are to be reviewed |
| `PEFLEET_SHOW_FILES` | The paths of these files, one on each line. Empty if a change is to be reviewed |
| `PEFLEET_SHOW_ADDRESS` | The path of a file. If the review has an address, write it into that file as soon as you know it. It has to begin with `http://` or `https://` |

Its exit code says how the review has ended:

| Exit code | Meaning |
|---|---|
| `0` | The person has finished, and has no comments |
| `10` | The person has finished. The standard output has the comments, as the worker should read them |
| Anything else | There is no result. The standard error says why |

- Together, the comments can have at most 100,000 bytes, as any text for a worker. Longer ones wait, and `inbox` names the file.
- There is no time limit. If nobody needs the review any more, the tool gets SIGTERM, and has 5 seconds to end what it has started, such as a server.
- **There is no exit code for an approval.** You approve in pefleet, so a tool in which other people can press "Approve" opens no gate.
- **The comments become part of the request to the worker.** So only use a tool in which nobody but you can write.
- **If the tool runs in the terminal,** add the line `# pefleet-review: terminal` at the top. `inbox` then gives it the screen until it ends. Its standard output goes to pefleet, so it has to draw on `/dev/tty`.

This one needs nothing but git and your editor. Put it into `.pefleet/extensions/review/editor`, make it executable, and set `PEFLEET_REVIEW_TOOL=review/editor`:

```bash
#!/usr/bin/env bash
# Read the work in an editor, and write comments above it.
# pefleet-needs: git
# pefleet-review: terminal
line="--- What you write above this line goes to the worker. ---"
page=$(mktemp) || exit 1
trap 'rm -f "$page"' EXIT
{
  printf '\n%s\n\n' "$line"
  if [ -n "$PEFLEET_SHOW_FILES" ]; then
    while IFS= read -r file; do
      printf '%s:\n' "$file"
      cat "$file"
    done <<<"$PEFLEET_SHOW_FILES"
  else
    git diff --no-ext-diff "$PEFLEET_SHOW_FROM" "$PEFLEET_SHOW_TO"
  fi
} >"$page" || exit 1
# The standard output is for the comments, so the editor gets the terminal itself.
# shellcheck disable=SC2086 # "code --wait" is two words.
${EDITOR:-vi} "$page" </dev/tty >/dev/tty || exit 1
grep -qxF -e "$line" "$page" || { echo "The line in the middle is gone." >&2; exit 1; }
comments=$(awk -v line="$line" '$0 == line { exit } { print }' "$page")
[ -n "${comments//[[:space:]]/}" ] || exit 0
printf '%s\n' "$comments"
exit 10
```

## Suggest a decision on an issue

Someone following an issue on a phone can suggest a decision. A person at the queue still has to read the work and confirm it in inbox. Use an issue goal with a branch at an ordinary gate, a running daemon and a [tracker that reads comments](ISSUES.md#one-issue-comment). Update the daemon too. An older one ignores these verdicts.

1. Run `pefleet inbox --here --proposal-target GOAL` locally. Share the two alternative lines and enough context for the person to know what is being reviewed, by a channel you trust. The issue alone cannot supply the target. Keep private work off public issues.
2. The person posts one whole line, either `pefleet propose TARGET approve` or `pefleet propose TARGET reject`, and gives you the permalink. No quotes, explanation or other text. For a correction write a fresh comment. Even an edit that restores the original text invalidates it.
3. Get the expected account ID independently. In your terminal run `pefleet inbox --here --proposal GOAL COMMENT_URL --by AUTHOR_ID`. Check the account, gate, commit and work. Confirm an approval with `y` and Enter. For a rejection use `n`, write your own feedback and submit it with Enter. Finished local review comments still go along. Quit to leave it undecided. Use ordinary inbox for any other action.

The target covers this queue, issue, goal, visit, steps, full branch tip, card and required artifacts. Other uncommitted edits are outside the review. Missing or unreadable required files and files above 4 MiB prevent confirmation. Question gates, parked goals and finishing without a PR use their usual flows.

Only opening this view and submitting the decision ask for the comment. A failure, a different author, a changed comment or stale work means you must start again. The daemon processes the saved local verdict and checks the work again. It does not consult the tracker. An edit after the final lookup cannot withdraw a local decision. You can withdraw a pending answer in ordinary inbox before it is claimed. A repeated link carries no permission for another visit.

## Gate verdicts from other tools

A review tool can approve or reject a gate by writing a file. This is for tools that decide by themselves, or in which other people decide. Your own `y` and `n` in [`pefleet inbox`](OPERATING.md#yes-and-no-at-a-gate) are such files too, with the source `inbox`.

1. Read which gates are waiting. `gates` prints one JSON object per line:

   ```bash
   pefleet gates
   ```

   ```json
   {"goal":"search","from":null,"fits":null,"gate":"design-review","since":1795400000,"note":"read notes/search.md","hold":false,"quick_decision":false,"paused_since":null,"needs_review":false,"branch":"pefleet/search","worktree":"/path/to/your/repo.worktrees/search","commit":"3f2a...","errand":false,"conditions":null,"ask_person":false,"look":null}
   ```

   [What these keys mean](#the-keys-of-gates) is below.

2. Write the verdict to a file in `$PEFLEET_HOME/verdicts/`. Use another name first, then rename it to `*.json` with `mv`, so that pefleet never reads half a file.

   ```json
   {"goal": "search", "gate": "design-review", "since": 1795400000, "commit": "3f2a...", "verdict": "reject",
    "feedback": "The note does not say how the index is updated", "to": "design", "source": "example-review"}
   ```

3. The next round applies it. While `errand` is `true`, an approval waits until the [errand](EXTENSIONS.md#watching-goals-that-wait) has ended.

A verdict has these keys:

| Key | Meaning |
|---|---|
| `goal`, `gate`, `since` | Which stop the verdict is for. Copy them from `gates`. `PEFLEET_STEP_STARTED_AT` in a watcher is another time, and a verdict with it is ignored. Required |
| `commit` | The commit that was reviewed, with its full name as in `gates`. If the branch of the goal is at another one when the verdict is applied, or git cannot say where it is, the verdict changes nothing. If git does not answer at all within 60 seconds, the verdict waits for the next round. Without it, or with `null`, the verdict counts for whatever is on the branch by then |
| `verdict` | `approve` or `reject`. Required |
| `feedback` | What to fix. Required for `reject`. With `approve`, nobody gets it: only the command `approve` can [tell the worker something](#approving-and-rejecting) |
| `to` | The work step to go back to. Defaults to the one before the gate |
| `source` | Who decided. Kept in the queue and the log |

**Give the `commit` if somebody can work on the branch during the review,** or if the answer can take long. Take the one that your tool has shown to the reviewer, and not what `gates` says when the answer is there. `commit` in `gates` is where the goal arrived, or where an errand that succeeded has left it. If somebody has added commits since, only the tip of `branch` has them, so show and name that one. It covers only what is committed. A design in the directory of the goal, for example, can change without it.

A verdict has the same effect as the `approve` and `reject` commands. Applied files move to `verdicts/applied/`. A file that is malformed, or is for another gate, an earlier stop at the same gate or another commit, changes nothing. It moves to `verdicts/ignored/`, with the reason in a `.reason` file next to it.

While pefleet applies a file, it is called `.taking.<PID>.<name>`. If that process ends before it is done, the next round takes the file up again, and the log says so. If another program has that PID by now, such as after a restart of the machine, the file waits until that program ends. If the verdict had been applied by then, the goal is not at that stop any more, so nothing happens twice, and the file goes to `verdicts/ignored/`. It goes there too if there is a newer file with the same name.

Any program that can write to this directory can pass a gate, and its feedback goes into the worker's prompt. Decide in your adapter whose verdicts to forward.

[examples/verdict-adapter.sh](../examples/verdict-adapter.sh) is an adapter for a made-up review tool. For a real one, change the part that reads the result. It names no `commit`, because its tool does not say which one was reviewed.

For a tool that you work in yourself, such as one that shows a change on your own machine, use a [review tool](#reviewing-in-a-tool-of-your-own). It needs no adapter.

### The keys of gates

| Key | Meaning |
|---|---|
| `goal`, `gate` | The ID of the goal, and the name of the gate |
| `since` | When the goal came to this gate, in seconds since 1970 |
| `from` | The address of the [issue](ISSUES.md) that the goal was made from, or `null` |
| `fits` | Why the goal [fits the policy for new goals](OPERATING.md#a-policy-for-new-goals), or `null` |
| `note` | What the pipeline says about this gate, with the values in place of the [placeholders](PIPELINES.md#prompt-files-and-rules), or `null`. If the goal was [taken over](WORKTREES.md#taking-over-existing-work) at this gate with `--note`, it begins with that text |
| `quick_decision` | `true` if the gate needs only a [quick decision](PIPELINES.md#quick-decisions). As with any gate, `errand`, `conditions` and `next_move` say whether it is up to you at the moment |
| `paused_since` | Since when a person has [paused](OPERATING.md#pausing-a-goal-at-its-gate) the goal at its gate, or `null` |
| `needs_review` | `true` if only a [finished review](#gates-that-need-a-review) opens the gate. If the goal has changed nothing, it opens without one all the same |
| `hold` | `true` if the goal [keeps its resources](CONCEPTS.md#how-long-resources-are-held) at this gate |
| `branch`, `worktree` | Where the work is. `worktree` is `null` if the goal has none, and `branch` if none is known |
| `commit` | Where the goal arrived, or where an errand that succeeded has left it. `null` if that is not known |
| `errand` | `true` while the worker is on an [errand](EXTENSIONS.md#watching-goals-that-wait) |
| `conditions`, `ask_person`, `look` | See below |
| `next_move` | Who has the next move, if a [follower](OPERATING.md#who-has-the-next-move) has said it: `next`, `text`, `url`, `since` and `at`. `null` without one, before its first answer, and if there is nothing to follow |

All of them are always there, and later versions can add some, so ignore what you do not know. They [keep their meaning](STABILITY.md), except for [what can still change](STABILITY.md#output-that-can-still-change).

`conditions` is `null`, or says what became of the [conditions of the gate](#gates-that-open-by-themselves). Leave out goals whose `conditions.state` is `due` or `asking`: pefleet is still asking, and perhaps nobody is needed. With `person`, `why` is the reason, and `name` the condition that gave it. `ask_person` is `true` if no gate of the goal opens by itself. `look` is `null`, or says why the goal has come [back to this gate](PIPELINES.md#back-to-the-gate): `check` is the check that needs a person, and `text` is what it said. `commit` is then the work that the check has looked at, or what an [errand](EXTENSIONS.md#watching-goals-that-wait) has made of it since.
