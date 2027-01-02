# Steps, pipelines and landing

## Steps and gates

A goal can have steps that run in order. A **work step** gives the worker a request, and is checked for completion like a goal. A **gate** stops the goal until a person approves, unless you let it [open by itself](GATES.md#gates-that-open-by-themselves) or it is only there [for questions](GATES.md#gates-for-questions). The same worker does all the steps.

Put the steps in a JSON file, for example `steps.json`:

```json
[
  { "name": "design", "prompt": "Write a design note in notes/search.md. Do not implement anything yet.",
    "done_when": { "artifacts": ["notes/search.md"] } },
  { "name": "design-review", "type": "gate", "note": "read notes/search.md" },
  { "name": "impl", "prompt": "Implement the design in notes/search.md.", "resources": ["db-schema"] },
  { "name": "acceptance", "type": "gate", "hold": true, "note": "try it out" }
]
```

```bash
pefleet add search "Add full-text search for bookmarks" --steps-file steps.json
pefleet add search-docs "Write docs/search.md about the search" --after search@acceptance
```

| Key | Meaning |
|---|---|
| `name` | Name of the step, unique within the goal. Same format as a goal ID, up to 24 characters |
| `type` | `agent` (a work step, the default) or `gate`. The first step must be a work step |
| `prompt` | The request. A work step needs this or `prompt_file`. The goal's own `prompt` is sent before it |
| `prompt_file` | A file with the request, looked up in `$PEFLEET_HOME/prompts/` and then among those that come with pefleet |
| `done_when.artifacts` | Files that must exist for this step to be complete |
| `resources` | Resources held only during this step |
| `repair_to` | Allow one [return to implementation](#return-to-implementation) before declaring the last step complete |
| `past_limit` | `true` lets the step begin although `PEFLEET_MAX_PARALLEL` goals run already, and before other goals that are not [urgent](CONCEPTS.md#putting-a-goal-first). Only for the last step, and only if it is a work step with `resources` of its own, so that such steps do not all run at once |
| `gate_again_min` | If a check of this step needs a person and nobody looks for this many minutes, the goal goes [back to its gate](#back-to-the-gate) and gives up its resources. Only for a work step with `resources` of its own, right after a gate, but not after one with `only_if_asked` |
| `checks` | Programs that decide whether the step is complete. See [Checks](EXTENSIONS.md#checks) |
| `timeout_min` | Timeout of this step in minutes. Defaults to that of the goal |
| `push` | `true` lets the worker push in this step. Without it, the request [tells the worker not to](#what-a-worker-reads) |
| `any_branch` | `true` lets the step end on a branch other than that of the goal, for example to split the work. Everything still has to be committed |
| `hold` | For a gate: `true` keeps resources while it waits |
| `note` | For a gate: a short note shown to the person. It can contain [placeholders](#prompt-files-and-rules), such as `read {{state}}/design.md` |
| `quick_decision` | For a gate: `true` says that the person needs only a minute there. See [Quick decisions](#quick-decisions) |
| `no_pr` | Allows a worker to [ask to finish without a PR](GATES.md#finishing-without-a-pull-request). `work` lists pairs of step name and exact checks, starting here. `gate` names the final gate. `files` lists evidence filenames in the goal directory. See `pipelines/full-pr.json`. Adding a step or changing those checks disables the offer until the list matches again. |
| `only_if_asked` | For a gate right after a work step: `true` lets the goal stop there only if its worker asks you something. See [Gates for questions](GATES.md#gates-for-questions). Not together with `approve_if` |
| `needs_review` | For a gate: `true` says that only a finished review of the change opens it, and `false` that it needs none, whatever `PEFLEET_NEEDS_REVIEW` says. See [Gates that need a review](GATES.md#gates-that-need-a-review). `true` does not go together with `quick_decision`, `only_if_asked` or `approve_if` |
| `approve_if` | For a gate: programs that can open it without a person. See [Gates that open by themselves](GATES.md#gates-that-open-by-themselves) |
| `watch`, `watch_checks` | For a gate: programs that look after the goal while it waits. See [Watching goals that wait](EXTENSIONS.md#watching-goals-that-wait) |

**Any other key is refused** by `add`, `adopt` and `change`, and by [`allow`](TEAM.md#sharing-with-a-team) in the pipelines of a project, because a check under a misspelled key would never run. So these files have no room for comments or keys of your own. Such a key can also be a sign that the pipeline was written for a newer pefleet. If a goal that is in the queue already has one, the key is ignored and the goal goes on, and `pefleet check` gives a hint. The same goes for the keys of a pipeline [on top of a shipped one](#on-top-of-a-shipped-pipeline).

`push` changes what the request says. It does not enforce anything: an agent that has the credentials can push in any step.

The paths in `done_when.artifacts` can contain `{{state}}` and `{{id}}`. In a goal with steps, only the artifacts listed on the steps count. `--artifact` applies to goals without steps.

### Quick decisions

Some gates need a long review, and others only a short look, such as at the result of a trial. If they look the same, the short ones wait as long as the reviews. Mark them:

```json
{ "name": "decide", "type": "gate", "quick_decision": true, "note": "keep the result of the trial? {{state}}/result.md" }
```

- **What it does:** such goals come first in [`inbox`](OPERATING.md#everything-that-needs-you-in-one-place), and `list` names them below its table. `inbox` and `list` leave them out while a [follower](OPERATING.md#who-has-the-next-move) says that the next move is not yours. The notification and `wait` say that it is a quick decision, and [`insights`](REPORTS.md#finding-the-bottleneck) has their time apart. It opens no gate, and changes nothing about slots, resources and the order in which goals run.
- **When to use it:** if a minute is enough. If every gate has the mark, it says nothing. No shipped pipeline has it, because their gates are for reviews.
- **If the gate is the last step,** `approve` ends the goal, whether you want to keep the result or not. `reject` sends the worker back to work, so it does not mean "drop it". What becomes of the branch is up to you.
- If the goal comes [back to the gate](#back-to-the-gate) because somebody has to look again, it counts as a review.
- **Goals in the queue keep their steps.** [`change --pipeline`](OPERATING.md#other-steps) brings the mark to a goal that has not reached the gate yet.

### What a worker reads

pefleet puts the request for a step together from these layers, in this order:

| Layer | Who writes it | Can a project change it? | What it counts for |
|---|---|---|---|
| Opening: "This is a request from pefleet." | pefleet | No | |
| Goal: its `prompt` | Whoever adds the goal | No. Until the goal starts, [`change --prompt`](OPERATING.md#changing-a-goal-in-the-queue) does | Says what is wanted |
| Step: its `prompt`, or the file in `prompt_file` | The pipeline | **Replace**, as a whole. Of the file, the first one counts: yours, that of the project, that of pefleet | Says which part of the goal to do now |
| [Rules](#prompt-files-and-rules): `all.md`, then that of the step | The project, and then you | **Add.** All are sent, and nobody can take away those of somebody else | Over the step. Yours count over those of the project |
| Feedback: the reasons for a rejection, or the answers to what the worker has asked at a [gate for questions](GATES.md#gates-for-questions). If there are both, the answers come last. Additional instructions that no worker had before the goal went back are in here too | Whoever rejected or answered: you, or [a program](GATES.md#gate-verdicts-from-other-tools) | No | Over the rules |
| A note to stop an old [errand](EXTENSIONS.md#watching-goals-that-wait), if the worker may still be on one | pefleet | No | Over that errand |
| Additional instructions | You, or your agent, with `continue` or [`approve --tell`](GATES.md#approving-and-rejecting) | No | Over all of the above. Only they can allow a push in a step without `push` |
| Ground rules | pefleet. The pipeline only sets values in them, such as `push` and `done_when.artifacts` | **No.** Nobody can replace them, add to them or leave them out | Over everything |

**What wins:** the later part, and the ground rules above all. The request for a step says so itself. The other requests below have fewer parts, and say only that the ground rules count above all. Two things are no contradiction: the goal says what is wanted, and the step which part of it to do now. And what the ground rules only allow, another part can still forbid, such as a rule of yours that says "never push" for a step with `push`.

**The ground rules** say how to declare completion and how to ask for a person, what to do if something is not there, what wins, to do only this step, which branch to use, whether the worker may push, to commit, that uncommitted changes keep the work from being finished (unless `PEFLEET_REQUIRE_COMMIT=0`), to put [notes](#notes-of-the-worker) for later steps and for you into `{{state}}/notes.md`, to write [the card](#a-card-for-the-gate) if a gate comes next or the worker needs a human decision, where the goal comes from, and which files must exist. Before a [gate for questions](GATES.md#gates-for-questions), they ask the worker to do one of two things, unless the goal has `ask-person`: write a card with its questions, or, if nothing is open, run `pefleet card --goal ID --nothing-open`. Without a worktree, they say nothing about the branch and about committing. So a prompt of your own need not say any of this. What you want to add to every request belongs into `rules/all.md`.

**Permissions.** Workers review scripts they write before running them. They must leave prompts to you and cannot bypass checks or change permissions.

**If something is not there** that the worker was told to use, such as a skill, a command or a file, the ground rules tell it to stop and ask you if the result depends on it. Otherwise it goes on, and says in its reply, and in its [notes](#notes-of-the-worker) and [card](#a-card-for-the-gate) if the request asks for them, what was missing and what it used in its place. If a request or a rule of yours says itself what to do then, such as "use the skill `x`, or review it yourself without it", that counts. pefleet does not look before the start whether everything is there. A common reason is that git ignores the file, because a new worktree has only what git tracks. [Copying untracked files](WORKTREES.md#copying-untracked-files) says how such files get there.

**Pushing.** Without `push`, the ground rules say "Do not push", and no goal, step, rule or feedback can lift that. If a step should push, give it `"push": true`. If you want it once, say it with `continue` or `approve --tell`, in so many words, such as "push the branch to origin". That counts for this one request. If a check then asks for a fix, or the worker has to declare completion again, the request says "Do not push" once more, so a fix stays unpushed until you allow it again. pefleet cannot tell who has run the command, so an agent that looks after your queue can allow it too.

Other requests have fewer layers:

| Request | Between the opening and the ground rules |
|---|---|
| [Errand](EXTENSIONS.md#watching-goals-that-wait) | What an errand is, the goal as a quotation if the worker may not know it, what the watcher found as a quotation, and the rules: `all.md`, and that with the name of the **gate** |
| [A question](GATES.md#asking-the-worker-something) | That this is an errand that changes nothing, the goal as a quotation if the worker may not know it, the question as a quotation, how to answer, and the same rules as for an errand |
| [Errand for a card](OPERATING.md#asking-the-worker-for-a-card) | The same, with how to write the card in place of what a watcher found. It forbids every change, whatever the rules say |
| A [check](EXTENSIONS.md#checks) asks for a fix | What the check said. No rules: the worker has had them with the step |
| `continue`, if the worker has the step already | Your text as additional instructions, or "Carry on from where you stopped." No rules either |
| The worker has declared completion, but something is missing | What is missing |

If a worker is only reminded that it has stopped, it gets a short text of pefleet and nothing else.

**What pefleet does not see:** the agent also reads files of its own, such as `CLAUDE.md`, and has its own settings. pefleet does not know what is in them, and the request does not mention them.

**To see a request before a worker gets it,** use `pefleet preview search --step impl`, or without any goal `pefleet preview --pipeline full-pr --step impl`. It shows all layers with whose words they are, from which file they come, and whether a file takes the place of another one. For a gate with `watch`, it shows the errand that its first watcher would send. It changes nothing, and does not look for contradictions.

**Before adding a rule**, check for a setting, a built-in or project instructions that already cover it. If only one step needs it, keep it there. During ordinary maintenance, `pefleet doctor` points out the same paragraph or list item in different rules of one start request, or in a rule and the selected shipped prompt or fixed ground instructions. Common means `rules/all.md`, step means `rules/STEP.md`. Lines count from one in each source, including the heading for ground rules. For private names, count pipelines in name order, unfinished goals in queue order and steps including gates. Substitute their names in the suggested command.

Compare the same `preview` before and after an edit. On a match it gives the bytes of each rule layer in request order, including substitutions and line breaks. The worker still gets every copy. Check the surrounding conditions, other users and stricter permissions before changing anything. Keep both commands' full output private.

The comparison ignores outer whitespace and list markers. It skips headings, single words, fenced examples and unsafe inputs such as links. It can miss paraphrases, rewrapped paragraphs and matches that depend on substitution. It does not compare errands, goal text, dynamically generated instructions or files read by the agent. A match cannot tell you whether instructions conflict or a rule is obsolete.

**Who runs all the checks?** The shipped `impl.md` asks for affected tests and any checks due during implementation. Look at the next worker that uses pefleet's own `suite.md` or `land.md`, whatever the step is called.

- With `suite.md` next, that worker runs the full set.
- With `land.md` next, implementation runs the full set and saves the report and tested commit for landing.
- With neither, implementation runs the full set before it finishes.

An inline prompt or a replacement file counts as neither. Check `pefleet preview` after changing a pipeline or a prompt. If you copy `impl.md`, choose one version of item 6 and remove its comment and the other alternatives. In a copy of `land.md`, keep the `separate` instruction and remove the `local` lines. Only the shipped files select alternatives automatically. Keep any earlier checks required by your project.

**If you replace a prompt of a shipped step,** the whole text is yours. Some things in it are needed by a check, another step or a program, so keep them:

| Step | What | Who needs it | Without it |
|---|---|---|---|
| `requirements` | `{{state}}/design.md` | `done_when`, the steps `design`, `impl` and `verify`, and the notes of the gates | The step is not complete |
| `impl` | Another agent reviews the work, started in this step | `review/ran` | The check sends the worker back |
| `impl` | The point about `segments.json` | A split goal that [goes back](#a-split-goal-that-goes-back) | Work can get lost between the branches, and `split/check` sends the worker back |
| `split` | `{{state}}/segments.json`, and branches that contain each other | `split/check`, `github/pr`, the watchers, and the steps `pr` and `verify` | The check sends the worker back. Without the file, the work counts as one branch |
| `pr` | A pull request for each branch, at its last commit and to the right base | `github/pr` | The check sends the worker back. It looks at the base only if `segments.json` names one |
| `pr` | `{{state}}/before-merge.md` and `after-merge.md`, [if a person has something to do](OPERATING.md#merging-what-you-have-allowed) | `github/mergeable` and `github/merge` | **Nobody notices.** A pull request can be merged before that was done |
| `verify` in `full-pr` | Fixes are in all branches, and pushed. Screenshots | `split/check`, `github/pr`, `github/screenshots` | The checks send the worker back. For the screenshots, there is only a warning |
| `suite` | `{{state}}/suite.md`, and the tested commit in `{{state}}/tested` | `done_when`, `suite/ran`, `trunk/land`, and the step `land` | The step is not complete, or the check sends the worker back |
| `land` | `{{target}}` is merged into the branch, and after a change `tested` is written again | `trunk/merged`, `suite/ran`, `trunk/land` | The check sends the worker back |

**An independent review in `impl`.** The shipped prompt asks the worker to give a fresh reviewer the purpose, the changes to look at and only the limits that apply. These include the sandbox, what to leave alone, what you approved, which tests may run and whose processes may be stopped. The reviewer should consider concurrent edits, interruptions and missing or late replies where they could affect the change.

The worker's tool decides what context the reviewer inherits. pefleet cannot guarantee isolation. The worker must keep private material out of the request and respect any rule against delegation. If it cannot delegate safely or the reviewer never replies, the shipped prompt tells it to ask you for a decision before declaring completion. Its own review cannot replace the independent review. `review/ran` checks the transcript for an agent call. It cannot tell what instructions the reviewer got or whether it replied.

### Prompt files and rules

A prompt file is read when the step starts, so an edit of your own files applies to the next request without restarting the daemon. [Shipped ones](INSTALL.md#updating) are read when the daemon starts. It can contain these placeholders:

| Placeholder | Becomes |
|---|---|
| `{{id}}` | The goal ID |
| `{{branch}}` | The branch of the goal |
| `{{base}}` | The commit the branch started from. For a branch that already existed, the commit it shares with the starting point of the goal |
| `{{target}}` | The branch the work is meant for, for example as the base of a pull request: the goal's `base` or `PEFLEET_BASE`, without the name of the remote. With `HEAD`, the branch that is checked out in `cwd` when the worktree is created. Tags and commits are not branches, so the goal has none then |
| `{{state}}` | `$PEFLEET_HOME/goals/<goal ID>`, a directory for files that do not belong in the repository |

The same placeholders count in the `note` of a gate, so it can say where a file of the goal is. They are replaced when pefleet shows the note, also in notifications and for other programs, and `queue.json` keeps the note as you wrote it. A request with a placeholder that has no value is not sent, but a note shows such a placeholder as it is. It also shows `{{target}}` as it is if the goal has no worktree. The notes of the shipped pipelines use this: those of `full-pr` and `full-trunk` name the file with the design, and those of `full-trunk` and `quick-trunk` the branch that the work goes to.

Rules are text added to the request for each step, and to errands. [What a worker reads](#what-a-worker-reads) says what counts if they contradict something. Put those for all steps in `$PEFLEET_HOME/rules/all.md`, and those for one step in `$PEFLEET_HOME/rules/<step name>.md`. They can contain the same placeholders. A project can bring [rules and prompts for everybody](TEAM.md#sharing-with-a-team). What only the agent that looks after the queue has to know does not belong into a rule, but into [its notes](OPERATING.md#notes-for-the-agent-that-looks-after-the-queue).

### Notes of the worker

Every step, and every errand that changes something, asks the worker in the [ground rules](#what-a-worker-reads) to record findings worth keeping, what it decided, what it left out and what it could not check. The worker appends these notes to `{{state}}/notes.md`, even if your requests do not mention them. [Tidying](WORKTREES.md#cleaning-up) keeps this file. Notes in a directory that git ignores disappear with the worktree. A worker can finish without writing notes if it has nothing to say or cannot write the file. pefleet starts Claude Code [with the permission for this one file](OPERATING.md#what-pefleet-allows-a-worker). Other files in `{{state}}` need yours.

Before parking for a [local login](OPERATING.md#checking-a-local-login-page), the worker records how to start the app again, the services and disposable state it needs, and the safe page in the notes. Keep credentials out. After a preparation request, check the app and dependencies again before asking for sign-in in the same window and session.

### A card for the gate

For the final review of a linked issue, the worker's request asks for evidence by requirement, earlier slices and child results, any remaining work and the next check. A replacement card should give the same comparison. Keep the evidence in the goal notes before cleanup. The worker can recommend a scope. Only the owner can [confirm the whole issue](ISSUES.md#what-counts-as-finished).

Even on a quick pipeline, name the result the person expects and where. In the report and card, separate changes on a branch, landing, simulated checks and what actually happened there. Give the revision and evidence for each result. If a required observation failed or is pending, preserve who can check next, how and what blocks them. A local observation can settle a local request. If you replace shipped prompts, carry these instructions into your own.

If a gate comes after a step, the worker writes the [card](OPERATING.md#writing-a-card) that you see in `pefleet inbox`, as the last thing before it declares completion. pefleet asks for it in the [ground rules](#what-a-worker-reads), so your requests need not mention it. What your `note` at the gate says is in there too. If you want something else in the cards of a project, such as how to try the result, say so in a [rule](#prompt-files-and-rules).

Before a [gate for questions](GATES.md#gates-for-questions), the worker writes a card only if it asks you something. Otherwise it says that nothing is open.

### Shipped pipelines and checks

| Pipeline | Steps |
|---|---|
| `full-pr` | `requirements`, `design`, the gate `decisions`, `impl`, `split`, `pr`, `verify`, and the gate `await-review` |
| `full-trunk` | `requirements`, `design`, the gate `decisions`, `impl`, `verify`, `suite`, the gate `await-review`, and `land` |
| `quick-pr` | `impl`, `pr`, and the gate `await-review` |
| `quick-trunk` | `impl`, `suite`, the gate `await-review`, and `land` |

```bash
pefleet add search "Build the search API" --pipeline full-pr
```

The first half of the name says how the work starts: `full` with a design, `quick` with the implementation. The second half says where it ends. `full-pr` was called `overnight` up to version 0.4.0, and `quick-pr` was called `quick`.

At `decisions`, a goal stops only if its worker [has questions about the design](GATES.md#gates-for-questions). If you want to read every design before the code is written, take a pipeline [like this one](EXAMPLES.md#a-feature-whose-design-you-approve).

All of them need worktrees and Claude Code. Designs, notes and records go to `{{state}}`, outside the repository, so the agent also needs permission to write there. It has that [for `notes.md`](#notes-of-the-worker) only.

- **`-pr`** ends in draft pull requests on GitHub. While a goal waits for your review, and after that until it is [cleaned up](WORKTREES.md#cleaning-up), its pull requests are [watched](EXTENSIONS.md#shipped-watchers) for conflicts and failed checks. These pipelines need the [GitHub CLI](https://cli.github.com/), a remote, and an agent that may push. They leave running all tests to your CI.
- **`-trunk`** ends on the branch that the work is meant for, in your local repository. All tests run in the step `suite` before you are asked. See [Landing on the trunk](#landing-on-the-trunk).

The step `split` in `full-pr` divides the work into several pull requests if it has more than about 500 changed lines, without tests, generated files and documents, or if it mixes concerns. It stays in one if no part is safe to release on its own, or if the change only deletes, moves or replaces mechanically. The worker judges this, and the shipped pipelines leave counting lines to the worker. For another size, write a rule into `$PEFLEET_HOME/rules/split.md`, such as `The guide for the size is about 300 lines, not 500.` Mixed concerns are still split then, unless the rule says otherwise.

The step `suite` runs what your repository asks for before a change goes in. It holds the resource `suite`, so two goals never run all tests at the same time, unless you give it [several places](CONCEPTS.md#several-places). To add it to a pipeline of your own, for example because you have no CI, copy the step from `quick-trunk`.

To change a pipeline, write only what differs into `$PEFLEET_HOME/pipelines/`, [on top of the shipped one](#on-top-of-a-shipped-pipeline), or copy it whole. Copy a request to `$PEFLEET_HOME/prompts/` to change it. Often a rule for the step is enough. Goals that are in the queue already keep their steps until you use [`change --pipeline`](OPERATING.md#other-steps).

| Check | Sends the worker back when | Settings |
|---|---|---|
| `review/ran` | it has not started another agent in this step | `PEFLEET_REVIEW_AGENT`: the type of agent that has to run. By default any agent counts, whatever its task was |
| `split/check` | `segments.json` is malformed, a branch lacks commits of the one before it, or something on the branch of the goal is [missing from the last branch](#fixes-after-a-split) | |
| [`split/size`](#how-much-there-is-to-review) | any one part exceeds the review limit | `PEFLEET_PR_LINES`, `PEFLEET_PR_DELETED`, `PEFLEET_PR_IGNORE` |
| `suite/ran` | there is no record that all tests passed on the files it has now. The worker writes the commit to `{{state}}/tested`. The check cannot see whether the tests really ran | |
| `trunk/merged` | its branch does not contain the latest commits of the trunk | |
| `trunk/land` | as for the two checks above. Otherwise it [puts the work on the trunk](#landing-on-the-trunk) | |
| `github/pr` | `segments.json` names no branches, a branch has no pull request, or the pull request is at another commit or goes to another branch | `PEFLEET_GITHUB_CLOSE_STALE=1`: close drafts of this goal that a new split left behind |
| `github/screenshots` | the goal changes certain files, and no pull request has an uploaded picture. As on the page of a pull request, what a merge of `{{target}}` (the local branch or that of `origin`) brings into the branch does not count | `PEFLEET_SCREENSHOT_PATHS`, `PEFLEET_SCREENSHOT_IGNORE`: regular expressions. Without the first, the check always passes |

`github/pr` and `github/screenshots` ask again later when GitHub cannot be reached or gives no answer. The GitHub CLI cannot upload pictures into a description by itself, so the worker needs another tool for that. In `full-pr`, a missing screenshot is only a warning.

The pull request of a goal that builds on another one with `--after` goes to the same branch. Until the other goal is merged, it contains that goal's changes too.

### Before publishing a branch

Checks run **after** the worker. A check on `pr` or `verify` comes too late for a push in that step. To [check for private text](EXTENSIONS.md#check-history-for-private-text), set up `PEFLEET_PRIVATE_HISTORY_FILE` locally and add this to a pipeline of your own:

```json
{
  "base": "quick-pr",
  "change": {
    "impl": { "add_checks": ["changes/private-history"] }
  }
}
```

A match parks the goal for a person. For local landing add the check to `land` with `"checks_before": "trunk/land"`. Changing a step's checks can disable its `no_pr` offer. Check the order with `pefleet preview --pipeline NAME`.

The result covers only the commits inspected. The check cannot prevent a push. If a worker adds commits later or splits work into several branches, check each final branch again before publishing, from a base already safe to share.

### How much there is to review

A cleanup that adds 300 lines and deletes 560 counts as 300 by default. To hear when any one pull request exceeds 500 lines, put this in `$PEFLEET_HOME/pipelines/full-pr.json`:

```json
{
  "base": "full-pr",
  "change": {
    "split": { "add_checks": [{ "run": "split/size", "on_fail": "warn" }] }
  }
}
```

After `split/check`, the worker gets all oversized branches in one request. If any still exceed the limit on the second try, pefleet records one warning and goes on. For `quick-pr`, use the same check on `impl`.

The check starts where the local branch and the goal's starting commit last shared history. This leaves out earlier work on a pull request taken over with `--pr`. For a part built on an earlier part, that earlier branch takes the place of the starting commit. Binary files contribute no lines.

Before landing, you can merge the target into the goal or any part without adding its changes to the count. For a split the check also follows each part back to its external base. Only history already in the part counts as merged.

The check looks at the local target and its same-named upstream, even when the local branch is behind. Without an upstream it uses the only fetched branch of that name, or the one on `origin` if several match. It does not fetch. Changes from a different fork, a deleted branch or a rewritten history may still count.

When the starting work and the incoming changes have diverged, the check uses `git merge-tree --write-tree` to combine them for comparison. This leaves the checkout and index alone. In a conflict it uses `-Xours` to keep the inherited lines in the comparison, so edits to resolve it count. If Git lacks a required option, conflicts remain, or several merged targets have diverged with no single newest one, the check reports that it is broken.

Run the check before landing. A branch already contained in the target counts as zero, just like a branch that only fast-forwarded to the target.

Set these in `pefleet.conf`:

- `PEFLEET_PR_LINES` is the limit per part, a whole number from zero up. A part exactly at the limit passes.
- `PEFLEET_PR_DELETED` is the percentage of deletions to add, a whole number from 0 to 100. At 25 the cleanup counts as 440. Fractions count too.
- `PEFLEET_PR_IGNORE` replaces the exclusions. By default the check skips directories named `tests`, `test`, `generated` and `docs`, and files matching `*.md`, `*.lock` or `package-lock.json` at any depth. Use comma-separated Git globs from the repository root, such as `PEFLEET_PR_IGNORE='**/tests/**,**/*_test.go,api/generated/**'`, or `-` to count every path.

### Return to implementation

In `quick-trunk` and `full-trunk`, a worker at `land` can find a reproducible failure in the approved change itself. For example, the approved event list contains a sentence where the format permits only an event name. The expected behavior must already be clear. The worker records the failed full run, leaves the work committed and requests a repair. pefleet releases the resources, sends the failure to `impl` in the same worktree and notifies you. The full pipeline repeats `verify` too. Both repeat `suite` and stop at `await-review`. Check the revised commit and approve it separately. The old approval stays in the history.

A copied pipeline can add `"repair_to": {"step":"impl","evidence":"tested"}` to the last work step. Name the actual earlier implementation step. Use a mandatory gate immediately before landing, with no `watch`, `approve_if` or questions. Only work steps may run from implementation up to review. They and landing must stay on the goal branch without push. Use a worktree. Require blocking checks on both the work step immediately before review and the final step. Keep the review, tests and landing protections. If implementation leads directly to review, require the full run there with `suite/ran` and write the report and tested ID there. Check that every repeated step is safe to repeat. A pipeline with `base` must opt in explicitly, for example:

```json
{"base":"quick-trunk","change":{"land":{"repair_to":{"step":"impl","evidence":"tested"}}}}
```

After updating, restart the daemon for the new shipped files. Review local prompt replacements and use `pefleet preview` to check the effective steps. Existing goals keep their steps. [Changing a pipeline](OPERATING.md#other-steps) only replaces steps that have not begun. For a goal already at land use manual rejection if needed. Keep the pipeline intact during repair.

**Worker protocol.** Only use the offer in the current ground rules, before completion. Clear the evidence file in the goal directory (a single name in goal ID format, up to 64 characters). Atomically replace `repair.json` there with a regular UTF-8 JSON file of at most 4096 bytes. Supply only numeric `version` 1 and strings for `kind` (`approved-change`), `goal`, `step`, `token`, `approved`, `head`, `target` (full commit IDs for the last three), `check`, `expected`, `actual` and `reproduction` (safe single lines of at most 400 bytes each). End with `PEFLEET_REPAIR: ID TOKEN` on its own line. Do not declare completion or ask for a decision alongside it. The worker judges cause and scope. pefleet checks request identity, evidence and the clean integrated branch. A report alone cannot start a repair.

### On top of a shipped pipeline

To add a check to a shipped pipeline, you need not copy it. A file in `$PEFLEET_HOME/pipelines/` can name one as its `base` and say only what differs. Everything else comes from the pefleet that is installed, so the next release brings its new steps, watchers and repairs to this pipeline too. A copy keeps what it had.

`pefleet doctor` points out possible copies in that directory and lists missing steps (including gates), checks, watchers and `watch_checks` by name. This is advice. A copy can omit a step on purpose. Check options such as `on_fail` and the order yourself. The comparison prefers the same pipeline name with a shared step. For a renamed copy it looks for a majority of steps in common in both lists (same name and gate or work), at least two, with a shared prompt file. It picks the fewest unmatched steps and skips ties. A heavily rewritten copy can escape notice.

```json
{
  "base": "quick-pr",
  "change": {
    "impl": { "add_checks": ["deny"], "timeout_min": 240 },
    "await-review": { "add_watch": ["my-watcher"] }
  },
  "insert": [
    { "after": "impl", "step": { "name": "suite", "prompt_file": "suite.md", "resources": ["suite"],
        "done_when": { "artifacts": ["{{state}}/suite.md"] }, "checks": ["suite/ran"] } }
  ]
}
```

Save it as `quick-pr.json`, and `--pipeline quick-pr` takes yours in place of the shipped one, as with a copy. Under another name, both are there.

| Key | Meaning |
|---|---|
| `base` | The name of a pipeline that comes with pefleet. Not one of yours, and not one of the project |
| `change` | For each step of the base that changes, by its name: what changes in it |
| `insert` | Steps of your own, each as `{ "after": STEP, "step": { ... } }` with the whole step. `after` names a step of the base or one inserted before. Several after the same step keep their order, and one that follows an inserted step stays right after it. A change is only for steps of the base |

A change of a step can have these keys:

| Key | Meaning |
|---|---|
| `add_checks`, `add_watch`, `add_watch_checks`, `add_approve_if`, `add_resources`, `add_artifacts` | Add to `checks`, `watch`, `watch_checks`, `approve_if`, `resources` or `done_when.artifacts` of the step, at the end. One that the step has already is left out, and `preview` and `doctor` say so. If the step has it with other settings, such as another `on_fail`, the pipeline is refused |
| `checks_before` | The name of a check of the step: the added checks come right before it. Checks run in their order, and the last one can change something, such as `trunk/land`, which lands the work. A check after it would come too late |
| `prompt`, `prompt_file` | The request. One of them takes the place of the other |
| Any other key of a step that is not a list, such as `timeout_min`, `push` or `note` | Its new value |

**Nothing can be taken away.** A change cannot set a list, `name`, `type` or `done_when`, nor a value `null`. For that, copy the whole pipeline.

**When the base is read.** The steps are put together when they are read, by `add`, `adopt`, [`change --pipeline`](OPERATING.md#other-steps) and `preview --pipeline`. A goal keeps the steps that it got. So a new release reaches the goals that are added after it, and those in the queue with `change --pipeline`. While a daemon runs, these commands use the shipped files of that daemon, so after an update, restart it first.

**If it no longer fits.** If the base has changed so much that a difference has nothing to apply to, for example because a step is gone, the commands above refuse the pipeline, say what is missing, and change nothing. No goal gets half a pipeline. `doctor` says so too, without stopping the goals in the queue, which have their own steps.

**To see it put together,** use `pefleet preview --pipeline quick-pr`. Before the request, it shows each step with where it comes from, and `doctor` shows the same:

```text
quick-pr is pipelines/quick-pr.json, yours, on top of pipelines/quick-pr.json of pefleet:
  impl          pefleet's, with yours: checks + deny, timeout_min 240
  suite         yours, after impl
  pr            pefleet's
  await-review  pefleet's, with yours: watch + my-watcher
```

Only your own pipelines can have a base. One of a [project](TEAM.md#sharing-with-a-team) has to list all of its steps, because everybody runs what was allowed, and a base would change with the pefleet of each person. A `--steps-file` has no base either. A pefleet older than this one refuses such a file with "steps must be an array".

### Fixes after a split

After a split, a fix may go only into the segment that it belongs to and the ones after it, and not to the branch of the goal. `split/check` asks for this much:

- Each segment contains the latest commits of the one before it. So a fix in a segment in the middle has to be merged into all later ones.
- The last segment once had exactly the same files as the branch of the goal has now. What came on top of that is fine. It is not enough that the branch of the goal was merged into it. If the goal gets new commits later, they have to come to the segments too.
- No file that the goal has changed is back in the last segment to what it was before the goal, as after a merge that went wrong. A renamed file is fine.

If it fails although the last segment is complete, merge that one into the branch of the goal, and remove there too what was taken out on purpose. The check passes as soon as both have the same files. This happens if a review asks you to drop a whole file, or if the goal gets new work while only the segments have a fix.

**What it cannot notice.** A later commit on a segment counts as a fix, also if it drops or spoils a part of a file. So does a merge that resolves a conflict wrongly, for example by taking the version of the trunk for a file that the goal has changed too. A lost file can pass for a renamed one if a similar file is new. And the check does not know about fixes: it wants the commits of one segment in the next, but not that a merge has kept what they changed.

### A split goal that goes back

If you reject a goal of `full-pr` to `impl` or an earlier step after its work was split, its segments and their pull requests stay as they are. They are now the state before your rejection:

1. The worker goes on [on the branch of the goal](WORKTREES.md#a-goal-that-goes-back), and not on a segment. The branch of the goal can lack fixes that only the segments got, for example after a review. So the request for `impl` tells the worker to compare it with the last segment first, and to merge that one if it has such fixes.
2. Until the goal has been through the step `pr` again, the pull requests do not show the new work, because only that step pushes it. Do not merge them in the meantime if your rejection is about what is in them. If the goal comes back to `await-review` with commits that are on none of them, `github/unpushed` says so there.
3. In `split`, the worker adds the new commits to the segments that they belong to, and merges each one into the next. So the step `pr` can update the same pull requests. If the work has to be divided differently, the worker uses new names. `split/check` then compares the last segment with the branch of the goal as before.

This is what the shipped requests ask for. If you have your own `impl.md`, take the point about `segments.json` from the shipped one. A fix for a single segment needs no way back to `impl`: without `--to`, `reject` at `await-review` goes back to `verify`, which may work on the segments.

### Landing on the trunk

In `full-trunk` and `quick-trunk`, approving at the gate means: this may go into the **trunk**, the branch that the work is meant for. That is `{{target}}`, usually the branch that was checked out when the goal started. The step `land` then does this:

1. The worker merges the current trunk into the branch of the goal. When two goals changed the same rule, even if Git sees no conflict, the request asks the worker to consult relevant notes from the other goal only if it can verify the goal and file in the same queue and repository. Notes can explain intent but grant no permission. If they are unavailable or `PEFLEET_QUEUE` points away from the default queue, the worker uses the request, changes and tests. It asks you about any unresolved choice of behavior.
2. The worker can reuse a complete run when the full commit ID in `tested` matches the report in `suite.md` and the commit has the same Git tree as the result. A changed tree, missing evidence or an older report without the ID calls for a full run on the merged work. Both `suite/ran` and `trunk/land` check the commit and tree. Only the worker checks the report. If the merge broke a test, the worker fixes the cause and runs all tests once more. The request tells the worker to do both without asking again, subject to any limits you set for landing. It may retry a failed test to find the cause if your instructions allow it. Passing that test alone does not replace the full run.
3. The check `trunk/land` moves the trunk forward to the result. It never forces anything.

An approved goal does not wait for a slot, because `land` has `past_limit`, and it comes before all others but [urgent ones](CONCEPTS.md#putting-a-goal-first) when `suite` has a free place. While it lands, it counts towards `PEFLEET_MAX_PARALLEL`, so no new goal starts in the meantime if the limit is reached.

Goals land one after the other, each tested on top of the one before. **Nothing is pushed.** pefleet does not fetch either, so if somebody else has pushed in the meantime, you find out when you push.

**Your checkout.** If the trunk is checked out in the main checkout, your files are updated with it, as `git merge` does. That leaves out the directories of submodules. Unstaged changes, staged changes and untracked files stay as they are. If one of them is in the way, or you are in the middle of a merge, a rebase or the like, nothing changes and the goal is parked. The same happens if another worktree has the trunk checked out. Git hooks do not run when the trunk moves.

**What you approved.** The merge can change the result after your approval. If only files with conflicts differ from what git makes of the commit you approved and the trunk, the work lands. The log names these files, and `git show --remerge-diff <merge>` shows how they were resolved. If the worker changed other files too, for example because a test failed after the merge or because you asked for it with [`approve --tell`](GATES.md#approving-and-rejecting), the goal is parked and you look again. The difference is in `{{state}}/landing.diff`. You are also asked if the work of another goal would land with this one, because it builds on that goal or has merged its branch, and that one has not landed.

If the gate [opened by itself](GATES.md#gates-that-open-by-themselves), nobody has looked, so `trunk/land` trusts the worker less. A resolved conflict may then only keep what both sides did. If the worker wrote a new line there, changed one, or left out a part of either side, the goal is parked and you look. The same goes for a conflict in a file that was renamed, in a binary file, and for a link or a changed mode.

When a goal is parked in `land`:

| Command | What it does |
|---|---|
| `accept` | Runs the checks again, and lands the goal if nothing is in the way any more. Use it when you have looked at the difference, or cleared your checkout |
| `continue` | Lets the worker go on. Use it if the trunk has moved, for example because you committed your changes to it |
| `reject` | Goes back to `suite`, or to `--to impl`, and then through the gate again |
| `done` | Ends the goal. **It does not land**, unless `trunk/land` is already running. The same goes for `done` at the gate. You can still run `git merge pefleet/<goal ID>` yourself |

Good to know:

- `reject` at the gate goes back to `suite`, the work step before it. Use `--to impl` if the code has to change.
- `done`, `reset` and `reject` do not stop a check that is running, for example during `accept`. If that is `trunk/land`, the work can still land after the command. The log says so. If pefleet ends at that moment, it says only that the answer of the check is lost, so look at the trunk yourself. Undo it with git if you do not want it.
- If pefleet is killed while `trunk/land` runs, the trunk may have moved already. The next round runs the check again. It sees that the trunk contains the work, and the goal goes on. If it was `accept` that ran it, the goal stays parked. Use `accept` again, or `approve` if it is [back at its gate](#back-to-the-gate) by then.
- `land` holds the resources `suite` and `land`. A goal parked there keeps them, so no other goal runs its `suite` or lands until you have dealt with it, or until it goes [back to its gate](#back-to-the-gate). If `suite` has [several places](CONCEPTS.md#several-places), it blocks only one of them, and other goals can still run their `suite`. See [How long resources are held](CONCEPTS.md#how-long-resources-are-held).
- A goal with `--after` starts when the other one has landed, from that result. If you use `done` on the other goal instead, the new one starts from work that is not on the trunk, and you are asked before it lands.
- If a goal started at a step of another one, as with `--after ID@await-review`, and you rejected that one later, do not use `accept`: it lands what you have rejected. The reason names the command to use instead. See [When the other goal is rejected](CONCEPTS.md#when-the-other-goal-is-rejected).
- A goal that started from a tag, a commit or a detached HEAD has no branch to land on, and is parked when `land` begins. Stop the daemon, set `target` of the goal in `queue.json`, start the daemon, and use `continue`.

#### Back to the gate

A goal that is parked in `land` so that you look again keeps all others from landing, for example for a whole night. With `gate_again_min`, it waits for you only for a while:

```json
{ "name": "land", "prompt_file": "land.md", "resources": ["suite", "land"], "past_limit": true, "gate_again_min": 10,
  "checks": ["trunk/merged", "suite/ran", "trunk/land"] }
```

If nobody looks within 10 minutes, the goal goes back to the gate before this step and gives up its resources, so the others can land. Nothing is undone: the branch keeps what the worker did. `list` says why the goal is there:

```text
search  gate  3/4 await-review  -  -  waiting for review for 5h: look again (trunk/land): Look again, ... After the approval, the worker changed more than ...
```

- **What you do:** read what the check names, such as `landing.diff`, and then `approve`. That approves the work as it is now, with what the worker added. The goal gets in line again, and the worker merges only what is new. `reject` works as at every gate.
- **As long as the goal is parked,** nothing is different: `accept` lands it at once. Each check that `accept` runs starts the minutes again. Once the goal is back at the gate, `accept` refuses and says so.
- **Conditions do not open the gate** for such a goal. A person has to look.
- This timer is only about checks that answer `20`. A person can separately [return an idle worker after a permission timeout](TROUBLESHOOTING.md#when-automatic-permission-review-times-out). A goal that is parked for another reason, such as a timeout or a question of the worker, stays parked.
- `trunk/land` also answers `20` if commits of another goal would land too, or if your checkout is in the way. The approval does not change that, so it asks again. Then use `accept` while the goal is parked.
- Goals that wait for this one with `--after ID@land` wait again, as after a rejection.
- No shipped pipeline has this key. Goals get a copy of their steps from `add`, so those in the queue stay as they are.
