# Gates

How to put a gate into a pipeline is in [Steps, pipelines and landing](PIPELINES.md#steps-and-gates).

## Approving and rejecting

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

The goal stays at its gate. The worker gets an [errand](EXTENSIONS.md#watching-goals-that-wait) that only reads: it is told to look at its work again, to give its reasons and to say what it does not know. If something should change, it says so and does not do it. If the question is one that you have to decide, it is told to say that first, with the options, and not to choose. The answer is what the worker says, and nobody has checked it.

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

This one is only useful as a veto next to another one, as in `["gate/small", "gate/nothing-to-do"]`: a worker can forget to write it down.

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

## Gate verdicts from other tools

A review tool can approve or reject a gate by writing a file. pefleet does not know or call any particular tool. Your own `y` and `n` in [`pefleet inbox`](OPERATING.md#yes-and-no-at-a-gate) are such files too, with the source `inbox`.

1. Read which gates are waiting. `gates` prints one JSON object per line:

   ```bash
   pefleet gates
   ```

   ```json
   {"goal":"search","from":null,"gate":"design-review","since":1795400000,"note":"read notes/search.md","hold":false,"quick_decision":false,"branch":"pefleet/search","worktree":"/path/to/your/repo.worktrees/search","commit":"3f2a...","errand":false,"conditions":null,"ask_person":false,"look":null}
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

[examples/crit-adapter.sh](../examples/crit-adapter.sh) is one for [crit](https://crit.md), which shows a change in your browser and takes comments on its lines. It is not part of the installation, so copy it. You start it for one goal at a gate, where you call pefleet:

```bash
path/to/crit-adapter.sh search
```

- It opens crit in the worktree, with what the goal has changed since its branch left the one that it is meant for. `--base REF` compares with another one, for example if the goal builds on work that is not on that branch yet, or `--base origin/main` if your local `main` is behind.
- **When you finish the review with open comments, the goal is rejected,** and the worker gets them with their paths and lines. It goes back to the step before the gate.
- **An approval in crit approves the gate only with `--approve`.** Without it, the script only says how to do that. crit takes every review without an open comment for an approval.
- If you end it in another way, such as with Ctrl-C or `crit stop`, nothing is passed on, and the goal stays at the gate. crit keeps your comments, and shows them when you start the script again for the same commits. Closing the tab of the browser ends nothing.
- crit shows all files that have changed, also those that your configuration of crit ignores, because the worker could have changed the one in the worktree.
- The verdict names the commit that you have seen. If the branch has moved on since, it does not count. If that happens during the review, the script prints your comments instead of passing them on.

It was written for crit 0.25.1 and needs `jq`. Everything about crit is in the functions `review` and `add_story`, and only the first one matters for another tool. Replace that one, leave the other out, and keep the rest.

#### With a story

crit can show the same changes as a story: in chapters by subject, with a short introduction. [examples/crit-story.md](../examples/crit-story.md) is a rule that lets the worker write one before the goal comes to the gate. Add it to the [rules](PIPELINES.md#prompt-files-and-rules) of the last work step before the gate, and to those of the gate itself, for [errands](EXTENSIONS.md#watching-goals-that-wait). For `quick-trunk` and `full-trunk`:

```bash
mkdir -p .pefleet/rules
cat path/to/crit-story.md >> .pefleet/rules/suite.md
cat path/to/crit-story.md >> .pefleet/rules/await-review.md
```

In `quick-pr` the last step is `pr`, and in `full-pr` it is `verify`. The rule counts from the next request on, also for goals that are in the queue already. The worker needs crit in its `PATH`, and the goal a branch that it is meant for. Without one, pefleet cannot fill in the rule, and does not send the request. Then start the script as before. It gives the story to crit and opens the review.

- **A story is only shown with the commits that it is about.** The worker puts it into `crit-story/` in the directory of the goal, under the names of both commits. If the branch has another commit by then, or you compare with another one by `--base`, the script says that there is no story about these, and opens the review without it. After a rejection or an errand, the worker writes a new one.
- If crit does not take the story, the script prints the reason, and the review opens without it.
- **It is the worker that explains its own work here.** Read it as that, and not as a review. It can leave out changed lines, but crit then shows them under "Support", and the script says how many places that are. Changes without lines, such as binary files, new names and other modes, are in no story. The script lists them, and the files are in crit's view of the whole diff.
- Comments and the approval work as without a story.

`crit story` can also have one written when you ask for it, by the program in its setting `agent_cmd`. You wait for that, and pay another agent for reading the change, which does not know what was decided on the way. It is the better choice if you want to hear it from somebody who has not written the code. The script would put the story of the worker in its place, so delete that file first.

### The keys of gates

| Key | Meaning |
|---|---|
| `goal`, `gate` | The ID of the goal, and the name of the gate |
| `since` | When the goal came to this gate, in seconds since 1970 |
| `from` | The address of the [issue](ISSUES.md) that the goal was made from, or `null` |
| `note` | What the pipeline says about this gate, with the values in place of the [placeholders](PIPELINES.md#prompt-files-and-rules), or `null`. If the goal was [taken over](WORKTREES.md#taking-over-existing-work) at this gate with `--note`, it begins with that text |
| `quick_decision` | `true` if the gate needs only a [quick decision](PIPELINES.md#quick-decisions). As with any gate, `errand`, `conditions` and `next_move` say whether it is up to you at the moment |
| `hold` | `true` if the goal [keeps its resources](CONCEPTS.md#how-long-resources-are-held) at this gate |
| `branch`, `worktree` | Where the work is. `worktree` is `null` if the goal has none, and `branch` if none is known |
| `commit` | Where the goal arrived, or where an errand that succeeded has left it. `null` if that is not known |
| `errand` | `true` while the worker is on an [errand](EXTENSIONS.md#watching-goals-that-wait) |
| `conditions`, `ask_person`, `look` | See below |
| `next_move` | Who has the next move, if a [follower](OPERATING.md#who-has-the-next-move) has said it: `next`, `text`, `url`, `since` and `at`. `null` without one, before its first answer, and if there is nothing to follow |

All of them are always there, and later versions can add some, so ignore what you do not know. They [keep their meaning](STABILITY.md), except for [what can still change](STABILITY.md#output-that-can-still-change).

`conditions` is `null`, or says what became of the [conditions of the gate](#gates-that-open-by-themselves). Leave out goals whose `conditions.state` is `due` or `asking`: pefleet is still asking, and perhaps nobody is needed. With `person`, `why` is the reason, and `name` the condition that gave it. `ask_person` is `true` if no gate of the goal opens by itself. `look` is `null`, or says why the goal has come [back to this gate](PIPELINES.md#back-to-the-gate): `check` is the check that needs a person, and `text` is what it said. `commit` is then the work that the check has looked at, or what an [errand](EXTENSIONS.md#watching-goals-that-wait) has made of it since.
