# Worktrees and existing work

## Worktrees

Each goal works in a git worktree of its own, created from the repository in its `cwd` (by default, the top of the main checkout, wherever in the repository you ran `add`). A goal whose `cwd` is not in a git repository is parked. Set `PEFLEET_WORKTREE=0` to let the workers run directly in `cwd` instead.

| | |
|---|---|
| Location | `<repository>.worktrees/<goal ID>`, next to the repository. If `cwd` is a subdirectory, the worker starts in the same subdirectory of the worktree. Once a goal has a worktree, it keeps that one as long as it exists |
| Branch | `pefleet/<goal ID>`, or the one you set with `--branch` |
| Reuse | An existing worktree is used as it is, unless its creation or removal [was cut off](TROUBLESHOOTING.md#a-worktree-that-is-not-whole), or it is on another branch [after the goal went back](#a-goal-that-goes-back). If only the branch is left, the new worktree continues from that branch |
| Cleanup | When the work is merged, or when you run `clean`. See [Cleaning up](#cleaning-up) |

### Starting point

When pefleet creates the branch of a goal, it starts from the first of these that applies:

1. The goal's `base`, if set.
2. The results of the goals in `after`. With several, pefleet merges them in the order you wrote them. `PEFLEET_MERGE_AFTER=0` turns the merge off, and such a goal then starts from `PEFLEET_BASE`.
3. `PEFLEET_BASE`, by default `HEAD` of the checkout in `cwd`.

If the starting point is a branch of a remote, such as `origin/main`, pefleet fetches it first. When the remote cannot be reached, the goal starts from the last known commit, and the log has a warning.

pefleet does not resolve merge conflicts. It undoes the merge, removes the new worktree and branch, and parks the goal with the names of the conflicting files. To go on, prepare a merged branch and set it as the goal's `base` in `queue.json`, or fix the branches of the earlier goals. Then use `continue`.

### A goal that goes back

A step with [`any_branch`](PIPELINES.md#steps-and-gates), such as `split`, can leave the worktree on another branch than that of the goal. If you then send the goal back to a step before that one, for example with `reject --to impl`, the work goes on on the branch of the goal:

- **If the worker is still there,** its request says to switch back first.
- **If a new worker has to start,** pefleet switches the worktree back before that. The log says so, and the request names the other branches of the goal. Nothing on them changes.

pefleet switches only if nothing is uncommitted, and only from a branch that the goal is known to have worked on: one on which such a step or an errand has ended. Otherwise the goal is parked, and the worktree stays as it is. The reason says what is in the way, such as uncommitted changes, a detached HEAD, another worktree that uses the branch of the goal, or a branch that somebody else may have checked out there. Put that right and use `pefleet continue`. [After a split](PIPELINES.md#a-split-goal-that-goes-back) says what becomes of the segments.

**If the reason says that no step of the goal is known to have ended there,** the branch may still be one of the goal. pefleet writes these branches down since 0.13.0, in `other_branches`, so it does not know those of a goal that was split before. Nor does it know a segment on which the worker has stopped before its step ended. See that nobody else uses the worktree and that everything in it is committed, and switch it yourself:

```bash
git -C <worktree> switch --no-guess --no-overwrite-ignore <branch of the goal>
pefleet continue <goal ID>
```

With `--no-overwrite-ignore`, git refuses instead of replacing a file that it ignores there and that the branch of the goal has too. The request does not name such a branch among the others of the goal. The shipped `impl.md` tells the worker to look into `segments.json`, which has all segments. If yours does not, or the goal goes back to another step, name the branch in a text for `continue`.

### Cleaning up

When a goal is done and its work is merged, the next round cleans up after it: it removes the worktree, closes the worker's place in the terminal with everything that is open in it, deletes the branch and takes the goal out of the queue. The notes of the goal in `$PEFLEET_HOME/goals/<goal ID>/` stay, and `goal.json` there has all that the queue knew about it.

**Files that git ignores are deleted with the worktree**, such as build output, or a local `.env` that was copied into it. Nothing else is lost:

- **Merged** means that the last commit of the branch is in the branch the goal was meant for (`target`), in the local one or in what was last fetched of the remote one. pefleet does not fetch for this. A merge commit and a fast-forward count.
- **A squash or a rebase does not count**, because the commits are other ones then. That includes most pull requests. Use `pefleet clean ID` for such a goal. The exception is one whose gate has [opened after the merge](OPERATING.md#gates-that-open-after-the-merge), because the follower has found its last commit to be merged. Its worktree and the place of its worker go, and its branch stays. If the worktree has something else checked out that is not in the work, it stays too.
- **A branch is never deleted** if it is not merged, if pefleet did not create it, or if another goal uses it. Branches on a remote are never touched.
- **A worktree stays** if it has uncommitted changes or untracked files, except for new files that the [setup](#running-a-setup-command) has left there and nobody has changed. You get one notification, and pefleet tries again later. It also stays while the worker is busy or asks something, and while another goal works in it. It stays too if you have locked it (`git worktree lock`).
- **The worker's place is closed first.** If the terminal does not answer or does not close it, the worktree stays, because an agent may still work there. In Herdr, it also stays if another agent is in the same workspace, for example one that you have started or renamed there, or if the worker is in another workspace by now. If no place was written down for the worker, but the terminal has one that runs, the worktree stays too. The next rounds try again.
- **A goal without commits stays**, unless its end was your own approval. A gate whose [conditions opened it](GATES.md#gates-that-open-by-themselves) does not count. Its result may be only on the screen. pefleet looks for commits in the reflog of the branch, since the last `reset`. Without a reflog it finds none.
- **Work that was [taken over](#taking-over-existing-work) stays**, until you use `clean`. `list` says when that was, and with which agent.
- **A goal that others name in `after` stays in the queue** until they have left it.

`list` says for each done goal why it is still there. `PEFLEET_TIDY=0` turns all this off in the rounds, and `pefleet tidy` does it once by hand.

When [disk space is low](OPERATING.md#when-little-disk-space-is-left), `list` and `doctor` point out **candidates for review**. A worktree at its starting commit can be a candidate even while the rounds leave it alone. The checks look for work in the tree, a worker or another goal using it, and evidence in git that the target contains the work. They advise keeping a tree even for ignored files or unchanged files from setup, because `clean` can delete those. If a check gets no answer, keep the tree and look again later.

The checks use local information. They cannot tell you whether a pull request is still open or whether the only copy of a result is on the worker's screen. Check both, save what you need and look again if anything has changed. Use only the IDs you have checked. Without IDs, `clean` tries **all** done worktrees, including those marked for keeping.

To end a goal yourself, whether it is merged or not:

```bash
# All finished goals
pefleet clean

# Only this one
pefleet clean tags-schema
```

`clean` removes the worktree of a finished goal and closes the worker's place, unless the worker itself [was taken over](#taking-over-existing-work) with `--agent`. That also ends watching. It keeps a worktree that has uncommitted changes or untracked files, unless these are new files that are just as the [setup](#running-a-setup-command) has left them, or files whose changes git was told not to show, or whose `HEAD` is detached at a commit that no branch or tag contains. It also keeps one if the terminal does not answer, does not close the place or has another agent in it, or, in Herdr and Orca, if a worker still runs in the worktree whose place pefleet does not know. In Rex and tmux, pefleet does not notice such a worker here, so close it before you clean up. If the worker itself was taken over, an answer of the terminal is not needed: that agent goes on, in a directory that is gone, and `clean` says how to end it. The next round takes the goal out of the queue, and deletes its branch if that is merged.

The ID of a goal that has left the queue like this cannot be used again while its notes are there. `pefleet rm ID` deletes them. Leave it out of `--after` too, and make sure that the new goal starts from a branch with its work.

### Removing a goal

`pefleet rm ID` takes a goal out of the queue, whether it is done, parked, at a gate or not started yet, and ends what pefleet has begun for it:

- **The place of its worker is closed**, whatever the worker does at that moment. `rm` refuses a running goal, so use `done` first then. As with `clean`, the place stays open if the terminal does not answer or has another agent in it.
- **The worktree is removed** if nothing is only there. It stays if it has uncommitted changes or untracked files, if its `HEAD` is detached at a commit that no branch or tag contains, or for any other reason for which `clean` keeps one. It also stays if the place of the worker was not closed, or if another goal in the queue uses it. Files that git ignores are deleted with it, such as build output or a local `.env`.
- **The branch always stays**, merged or not.
- **What was [taken over](#taking-over-existing-work) stays:** the agent, and a worktree that was there before. `rm` says how to end the agent. If pefleet has started another worker since, it closes that one.

The goal leaves the queue also if something stays, and the exit code is `0` then too. `rm` says what it has closed and removed, and for what stays, why, and what you can do. pefleet does not look at it again. If you interrupt `rm` before the goal has left the queue, nothing changes. After that, the log has a line with `RM` that names the place and the worktree, and the exit code is another one. While another pefleet cleans up after the goal, `rm` does nothing and says so.

`pefleet rm ID --keep` leaves the worker and the worktree as they are, for example if you want to go on there yourself. A new goal with the same ID [is parked](TROUBLESHOOTING.md#an-agent-that-belongs-to-another-goal) as long as the old worker is there. In Rex and tmux, this is so only if both would work in the same checkout.

### Copying untracked files

A new worktree contains only the files git tracks. Local settings and installed packages are missing, and so is a skill or a script that git ignores. Nothing else is copied by default. If a request or a rule names such a file, commit it or have it copied as described here. Otherwise the worker does not find it, and [asks you or goes on without it](PIPELINES.md#what-a-worker-reads). Both help only new worktrees. If a goal has stopped because a file is missing, copy that into its worktree by hand, and use `pefleet continue`.

**For everybody:** a file `.worktreeinclude` at the top of the repository names ignored files for each new worktree. It has the syntax of `.gitignore`. [Claude Code](https://code.claude.com/docs/en/worktrees#copy-gitignored-files-into-worktrees) and other tools read the same file.

```
.env.local
config/*.local.json
vendor/cache/
```

- **It counts only as it is committed on the base branch, and once you have allowed it** with [`pefleet allow`](TEAM.md#sharing-with-a-team). That also shows which files it names at the moment. Until then nothing is copied because of it. `add`, `start`, `run` and `check` mention that, but no work stops.
- **Only files that git ignores are copied.** A directory that matches is copied with its contents. Links are copied as links.
- **In a directory that is ignored as a whole, only the patterns that name this directory match.** So `**/.env` does not reach into `node_modules`. `vendor/**/config.json` reaches into an ignored `vendor`, and `**/.claude/skills/*.md` into each ignored `.claude`. But `config/**/*.key` does not reach into an ignored `config/secrets`: write `config/secrets/*.key`.
- **Never copied because of a pattern:** other repositories and worktrees inside of yours, except for bare ones, and the directory of the queue.
- If you also use [Orca](https://orca.dev/docs/model/orca-yaml), write only plain paths. It skips patterns.

**For yourself,** list more files or directories in a setting, or for one goal:

```bash
# For every goal, in pefleet.conf
PEFLEET_WORKTREE_COPY=".env.local:config/local.json"

# For one goal, in addition to the setting
pefleet add tags-api "Implement the API for tags" --copy vendor-cache
```

- Write paths relative to the top of the repository. Patterns do not work here. A directory is copied with its contents.
- They add to what `.worktreeinclude` names. Neither takes anything away from the other.
- A path is copied only if it exists in the original checkout, git ignores it there, and the worktree does not have it yet.
- Absolute paths, paths with `..` and anything in `.git` are never copied. `add --copy` refuses them.

**For both,** git also has to ignore the copy in the new worktree, or a worker could commit your `.env`. What counts there is the `.gitignore` of the branch that the goal starts from, and that can be another one than in your checkout, for example if you have not committed a new line yet.

- **A path that cannot be copied does not stop the goal.** The worker starts without it. The log and the goal's `copy_skipped` say why.
- **To have a file copied whatever the branch says,** add it to `.git/info/exclude` in your main checkout. It has the syntax of `.gitignore`, counts for all worktrees and branches of the repository, and is never committed. Only a line with `!` in the `.gitignore` of a branch goes before it. Files are copied only into new worktrees, so for a goal that has started without the file, copy it by hand.
- **A directory has to be ignored itself,** as with `cache/`. With `cache/*`, a line such as `!cache/keep` could take some of it back.
- **Not copied either:** a `.gitignore` that has lines with `!`, unless its directory is ignored itself, because git could stop ignoring other copies. The same goes for what is behind a link in the new worktree.
- pefleet looks at this once, when it copies. If the worker then changes `.gitignore`, or goes to a branch with another one, git can show the file. A line in `.git/info/exclude` helps there too.

Files are copied only into a newly created worktree. The agent can read everything you copy. Keep that in mind for files with secrets.

### Running a setup command

To install packages or generate code before the worker starts, give pefleet a command. Nothing runs by default.

```bash
# For every goal, in pefleet.conf
PEFLEET_WORKTREE_SETUP="./scripts/prepare-worktree.sh"

# A different command for one goal
pefleet add tags-api "Implement the API for tags" --setup "./scripts/prepare-worktree.sh --with-fixtures"

# No setup for this goal
pefleet add tags-notes "Write a design note about tags" --setup ""
```

`prepare-worktree.sh` stands for a script in your own repository.

A project can bring a [setup for everybody](TEAM.md#sharing-with-a-team).

- **How it runs:** with `bash -c`, at the top of the worktree, without standard input. It runs after merges and copies, and before the worker starts.
- **Permissions:** it runs with the same permissions as pefleet. The agent's permission settings do not apply.
- **Failure:** a nonzero exit code, or running longer than `PEFLEET_SETUP_TIMEOUT_SECS`, parks the goal before the worker starts. The time limit also stops the processes the command started. The full output is in `$PEFLEET_HOME/setup/<goal ID>.log`.
- **Repeats:** after a failure, fix the cause and use `continue`. The setup runs again, so write it in a way that allows this. After a success it does not run again in the same worktree.
- **Files it creates:** git should ignore them. Otherwise they get into the worker's commits or block completion. pefleet logs a warning and records them in `setup_run.dirty`. If it only copies files, let git ignore them, for example in `.git/info/exclude`. Then [`.worktreeinclude`](#copying-untracked-files) can name them instead.
- **What is left of them at the end:** new files that git does not ignore do not keep the worktree when pefleet cleans up, as long as they are exactly as the setup has left them. For this, pefleet remembers up to 500 of them in `setup_run.left`. If somebody changes one or adds another, the worktree stays with all of them. It also stays if the setup leaves more than that, was cut off by `stop` and has run again, or leaves a new `.gitignore` or `.gitattributes`, or a change to a file that git tracks, such as a lock file. What was there before the setup never counts as its own, but what somebody else writes there while it runs does.
- **Other goals wait:** rounds stop while a setup runs.
- **Stopping the daemon:** `stop` also ends a setup that is running. The next daemon parks the goal, and `continue` runs the setup again.
- **Without worktrees** (`PEFLEET_WORKTREE=0`), no setup runs.

The command gets these variables:

| Variable | Meaning |
|---|---|
| `PEFLEET_GOAL_ID` | ID of the goal |
| `PEFLEET_GOAL_WORKTREE` | The goal's worktree |
| `PEFLEET_GOAL_WORKDIR` | The directory the worker will start in |
| `PEFLEET_GOAL_BRANCH` | The goal's branch |
| `PEFLEET_GOAL_REPO` | The main checkout of the repository |
| `PEFLEET_HOME` | [Where the state is](REFERENCE.md#where-the-state-is) |

**One script for several tools.** Tools have no common file for such commands, but they can call the same script. They differ in how it finds the main checkout:

```bash
#!/usr/bin/env bash
# scripts/prepare-worktree.sh: prepares a new worktree, whichever tool has made it
set -euo pipefail

# From pefleet, Conductor or Orca, or else from git
main=${PEFLEET_GOAL_REPO:-${CONDUCTOR_ROOT_PATH:-${ORCA_ROOT_PATH:-}}}
if [ -z "$main" ]; then
  main=$(git worktree list --porcelain | sed -n '1s/^worktree //p')
fi

pnpm install --frozen-lockfile
# Too large to copy, and nobody changes it. Some tools also call this in the main checkout itself
[ "$main" -ef . ] || ln -sfn "$main/.model-cache" .model-cache
```

Git has to ignore `.model-cache` without a slash at the end of the pattern, because a link is no directory. Use `.worktreeinclude` for files to copy, so that the script does not have to.

## Working on a pull request that exists

A goal can repair or continue a pull request that is open already, such as one of a colleague, or one whose tests fail after a change of `main`. Name it when you add the goal, with its branch:

```bash
git fetch origin feature/search:feature/search
pefleet add fix-search "Merge main into this pull request and fix the failing tests there." \
  --pipeline quick-pr --branch feature/search --pr https://github.com/o/r/pull/12
```

- The worktree is on that branch, and the worker commits and pushes there. pefleet never creates the branch, and [cleaning up](#cleaning-up) never deletes it.
- The work of the goal starts at the tip of the branch, when the worktree is made. So checks, the review and the card see what the goal added, and not the whole pull request. What a merge of the base brings counts as its work.
- The worker is told to open no other pull request, and to leave the description, the base and the draft state alone.
- `github/pr` asks GitHub about exactly that address, and the watchers, the follower and `github/merge` follow only it. A worker cannot add another one. See [the checks](EXTENSIONS.md#shipped-watchers).
- `add` refuses the goal if the branch is not here, or not where its remote-tracking branch was when you last fetched. It does not ask GitHub. Whether the pull request exists, is open, comes from that branch and goes into the target branch, the check `github/pr` finds out at the end of the step `pr`. It parks the goal if not. For a pull request into another branch than `PEFLEET_BASE`, add the goal with `--base origin/<that branch>`. A pull request from a fork that is not a remote here cannot be named.
- One goal names one pull request. For two, add two goals. If one is stacked on the other, add the second with `--after`.
- A pipeline whose steps work on [other branches](PIPELINES.md#steps-and-gates) (`any_branch`), such as `full-pr`, is refused. Use `quick-pr`, or steps of your own.
- `change` cannot set or remove the pull request. To correct it, remove the goal with `rm` and add it again.

## Taking over existing work

`adopt` puts work into the queue that was started without pefleet, or with another orchestrator. The goal begins at a later step, with a branch that exists already, and if you like with its worktree and the agent that works there.

```bash
# The pull requests are open and wait for a review. Keep the agent and its conversation
pefleet adopt search "Build the search API" --pipeline full-pr --at await-review \
  --branch feature/search --worktree ../search --agent searcher --base origin/main \
  --note "Decide whether the new index may stay"

# Only a branch is left. A new worker goes on with the implementation
pefleet adopt tags "Add tags to bookmarks" --pipeline quick-pr --at impl --branch feature/tags
```

`--at` names a gate or a work step:

- At a gate, the goal waits there for you. With `--note TEXT`, you also get a notification with that text, and the text stands before the note of the gate in `list`, `gates` and `state`. pefleet shows it as you typed it, without replacing placeholders. It is about this one stop: after `approve` or `reject`, it is gone, also if the goal comes back to the gate.
- At a work step, it is `waiting`, and the next round gives that step to the worker.
- At a work step with `--park REASON`, it is parked there. `list` shows the reason. `continue` gives the whole step to the worker. `accept` works only after that, because the worker has not declared anything to pefleet yet.

All steps before that count as reached, at the commit the branch is at now. From there on, the goal is like any other.

| Option | Meaning |
|---|---|
| `--pipeline NAME`, `--steps-file JSON` | The steps. One of the two is required |
| `--at STEP` | Where the goal is. Required |
| `--prompt-file FILE` | Read the prompt [from a file](REFERENCE.md#a-text-from-a-file), in place of `<prompt>` |
| `--branch NAME` | The branch, which has to exist locally. Required. `adopt` never creates one, and neither does pefleet later if this one is deleted |
| `--worktree PATH` | The worktree of the work. It is used where it is. Without it, the next work step creates one at the usual place |
| `--agent NAME\|PANE` | A running agent in that worktree, by its name or its pane ID. Herdr only. pefleet renames it to `pf-<goal ID>`. Without it, the next work step starts a new worker. Until then, there is nobody for errands, so the watchers of a gate do not run, unless an errand [may start a worker](EXTENSIONS.md#if-the-worker-is-gone) |
| `--park REASON` | Park the goal at the work step |
| `--note TEXT` | At a gate: what the person has to decide, or why the work was taken over |
| `--base REF` | The branch the work is meant for, such as `origin/main`. Defaults to `PEFLEET_BASE`. With `HEAD`, that is the branch checked out in the main checkout |
| `--base-commit SHA` | Where the branch started. Defaults to the commit it shares with the base |
| `--asked WATCHER=KEY` | An [errand](EXTENSIONS.md#watching-goals-that-wait) that the worker has had before. It is not sent again. Repeatable |
| `--resources`, `--timeout-min`, `--cwd`, `--agent-kind`, `--agent-args`, `--backend` | As for `add` |
| `--fits REASON` | Why the work fits the [policy for new goals](OPERATING.md#a-policy-for-new-goals). Needed if there is one, before anything else is looked at |
| `--copy`, `--setup` | As for `add`, but only for a worktree that pefleet creates. Setup does not run in one that was taken over |

Before you use it:

- Stop whatever has driven the work so far. pefleet cannot see another orchestrator.
- Put files that earlier steps would have left outside the repository, such as `design.md` or `prs.json`, into `$PEFLEET_HOME/goals/<goal ID>/`. The note of a shipped gate can name `design.md` too, whether it is there or not. Do it first: a running daemon can start the step within seconds.
- If you have updated pefleet, restart the daemon. An old one does not know that a goal can have its worktree elsewhere.

`adopt` checks everything before it changes anything. Among other things, it refuses

- a branch that is checked out anywhere but in `--worktree`, and a worktree on another branch, unless the current or an earlier step has `any_branch`,
- the main checkout as the worktree,
- a branch that an unfinished goal uses, and a worktree that any goal uses, even a done one, or will use when it starts,
- an agent that is not idle, that works outside the worktree, or that is the worker of another goal,
- resources that the goal would hold at once, as a parked goal or at a gate with `hold`, while another goal has them.

pefleet never closes the terminal of an agent that it took over, because other things of yours may be in there. `clean` removes the worktree and leaves the agent running. It says when the agent was taken over, and what ends it if nobody needs it:

```text
The agent pf-search was taken over (adopt at 2026-12-15 14:03:11, with the agent searcher), so it keeps running
  To end it if nobody needs it: herdr pane close w90:p1
  To give it its old name back: herdr agent rename pf-search searcher
```

If the agent is not in the pane any more in which it was taken over, `clean` names the pane and no command, because it may be another one with the same name, such as that of another queue. Have a look at it first.

**Only `adopt` takes work over,** but an agent that looks after your queue can have called it. The log has a line with `ADOPT` then. `add` with an ID that was used before, `reset` and `continue` do not. `adopt --agent` also takes a worker that pefleet had started for a goal that is no longer in the queue, and then pefleet does not close that one either. If an agent that was taken over ends and pefleet starts a new worker for the goal, that worker is like any other, and `clean` closes its place.

If you `reset` the goal after `clean`, rename or close the agent first. Otherwise the goal is parked, because the agent has lost its directory.

If `adopt` is killed in the middle, the agent may have its new name while the goal is not in the queue. Run it again with `--agent pf-<goal ID>`, or rename the agent.

To go back, remove the goal first, and then give the agent its old name. In the other order, a daemon could find the goal without a worker and start one. `adopt` and `rm` print the command for your case.

```bash
pefleet rm search
herdr agent rename pf-search searcher    # or --clear, if it had no name
```

`rm` refuses a running goal. Use `done` first then. It also deletes `$PEFLEET_HOME/goals/<goal ID>/`, so save what you need from there. The branch and the worktree stay as they are, and so does an agent that was taken over. If pefleet has started a worker for the goal, `rm` [closes that one](#removing-a-goal).
