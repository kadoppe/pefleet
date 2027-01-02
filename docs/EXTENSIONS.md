# Write an extension

A check is a program that looks at the work of an agent before pefleet accepts it. In any repository with a `README.md` that is committed:

```bash
pefleet extension new no-todo
echo "TODO: later" >> README.md
pefleet extension run no-todo
```

The first command makes the file `.pefleet/extensions/no-todo`, which works at once. The second gives it something to find, in a file that git knows. The third runs it on your changes, and says what pefleet would do.

You need no queue, no goal and no agent for this. **The exit code is the answer:** 0 is fine, 10 is for the worker, 20 for a person, 30 for later. Anything else means that the check itself is broken. What it prints is the message.

To use it, name it in a [step](PIPELINES.md#steps-and-gates), as in `{ "name": "impl", "prompt": "...", "checks": ["no-todo"] }`. Such steps are in the file that a goal gets with `pefleet add ... --steps-file steps.json`, or in a pipeline of yours. There is also a second kind, the [watcher](#a-watcher), which looks after a goal while it waits for you, and a third, the [condition](GATES.md#conditions-of-your-own), which can open a gate without you. A [tracker](ISSUES.md#another-tracker) is another kind of program, which asks a service about issues, and so is a [follower](OPERATING.md#who-has-the-next-move), which says who has the next move at the gates, and a [checker for the text of cards](OPERATING.md#a-checker-for-the-text-of-cards). A [check of issues](ISSUES.md#a-check-of-your-own) says what an issue lacks when a goal is made from it. The rules for checks and watchers in full are further down, under [Checks](#checks) and [Watching goals that wait](#watching-goals-that-wait).

## Your first check

If git does not ignore `.pefleet/` in your repository yet, `new` says so. Put it into `.gitignore`.

The three commands above end like this, and `echo $?` then says `10`:

```text
It ended with 10 after 0.1s: the worker has something to fix.
You added these lines. Do what they say, or take them out:
+TODO: later

What pefleet would do: send the worker this, and the ground rules
  | You declared completion, but a check found something to fix. Fix it, then declare completion again.
  |
  | You added these lines. Do what they say, or take them out:
  | +TODO: later
If the next answer is 10 again: park the goal.
Nothing in pefleet has changed. In a goal, everything would be committed before the check runs.
```

Take the line out of `README.md` again, and the answer is `0`.

**If you are on a branch with work that is committed,** say what to compare it with: `pefleet extension run no-todo --base main`. Otherwise it can happen that pefleet looks only at what is not committed. The line "This is the branch itself" in the output tells you so, and [Trying one](#trying-one) says why.

This is the file that `new` has made:

```bash
#!/usr/bin/env bash
# Check: the goal adds no TODO.
set -euo pipefail   # an error ends this with a code that pefleet calls broken, never with "fine"
export LC_ALL=C     # awk reads bytes, so no encoding stops it

# What has changed since the goal began. Unlike `git diff`, this does not depend on anybody's settings for git.
# With -M, a file with a new name is no new file, and with -a, git shows what it would only call binary.
todos=$(git diff-index -p -M -a "$PEFLEET_GOAL_BASE" -- | awk '/^\+.*TODO/ && !/^\+\+\+ /')
if [ -n "$todos" ]; then
  echo "You added these lines. Do what they say, or take them out:"
  echo "$todos"
  exit 10           # the worker gets what this has printed
fi
```

- **`set -euo pipefail`** is the safe way to begin a check in bash. Without it, the script goes on after an error, and its end says `0`.
- **`PEFLEET_GOAL_BASE`** is the commit the branch started from, so the difference to it is what the goal has changed. If the worker has merged `main`, what came with that is in there too, see [below](#only-what-the-goal-has-changed-itself). Two more [variables](#variables) that many checks need are `PEFLEET_GOAL_BRANCH`, the branch of the goal, and `PEFLEET_GOAL_STATE`, a directory where you can keep something.
- **`exit 10`** comes after the text, because the text is what the worker gets. Begin with what it has to do: after 4,000 characters, the rest is cut off.
- A check runs at the top of the worktree of the goal. It can be in any language. `pefleet extension new NAME --python` makes the same one in Python.

In place of the line with `todos=`, put what you want to find, and change the comment, the name and the text with it. Keep the form: first the result into a variable, so that an error ends the script, and then the question about it. Change one thing at a time, and use `extension run` after each.

If you only want to know which files have changed, use `git diff-index --numstat`. With `--name-only`, git can also name files that have only been written again, without a difference.

### Only what the goal has changed itself

A worker often merges `main` into its branch, and a check that looks for something new then finds what others have written. This can also hide that the goal itself lacks it. With these lines, the check compares with the `main` that was merged:

```bash
base=$PEFLEET_GOAL_BASE
merged=$(git merge-base HEAD "refs/heads/$PEFLEET_GOAL_TARGET")
older=$(git rev-list --count "$merged..$base")
if [ "$older" = 0 ]; then base=$merged; fi    # otherwise the goal began with work that is not on main yet
```

`PEFLEET_GOAL_TARGET` is the branch that the goal is meant for, such as `main`. If a goal has none, this check counts as broken. It is the local branch, so keep that up to date if workers merge `origin/main`. And once the goal has landed on that branch, nothing is left to find, so use this only in steps before that.

If the starting commit includes work absent from the target, the example keeps the starting commit and can still count incoming changes. [`split/size`](PIPELINES.md#how-much-there-is-to-review) handles that case by merging the shared target history into the inherited work for comparison. It also looks for a fetched target.

### When a person has to decide

With `20`, the text is for you and not for the worker. The goal is parked, and `pefleet accept` runs the check again. So the check has to notice that you have agreed, or it says `20` once more. A file is enough for that:

```bash
deleted=$(git diff-index --name-only --diff-filter=D "$PEFLEET_GOAL_BASE" -- :/CHANGELOG.md)
agreed=$PEFLEET_GOAL_STATE/may-delete-changelog
if [ -n "$deleted" ] && [ ! -e "$agreed" ]; then
  echo "The goal deletes CHANGELOG.md. If that is right: touch '$agreed', and then use accept."
  exit 20
fi
```

The worker could create that file too. This keeps it from a mistake, but not from getting around the check.

## Three mistakes

**An error that looks like "fine".** This is the worst one, because nobody notices it. This check says `0` if git fails, if `PEFLEET_GOAL_BASE` is missing, and if `grep` finds nothing:

```bash
found=$(git diff "$PEFLEET_GOAL_BASE" | grep TODO) || exit 0    # wrong
```

Let an error end the script with its own code. `if` and `||` hide errors, also with `set -e`. `grep` ends with 1 if it finds nothing and with more if it fails, which is easy to mix up. `awk` ends with 0 whether it finds something or not, and with more only if it fails. And look at where the text comes from: a color or a diff program in somebody's settings changes what `git diff` prints, and then nothing is found. `git diff-index -p` does not use these settings.

**`exit 1` for something that the worker has to fix.** `1` always means that the check is broken. The goal is parked, and the worker hears nothing. If your check notices itself that it cannot go on, this is the right end: write the reason to the standard error (`>&2`), and use `exit 1`. But what the worker has to fix needs `10`. If `1` meant that, the output of a script that has crashed would go to an agent as an instruction.

**Text of strangers in the output.** What a check or a watcher prints is an instruction to an agent. Do not print what anybody can write, such as comments on a public pull request or the log of a build.

## A watcher

While a goal waits at a gate for your review, the world goes on. A watcher looks at such a goal from time to time, and if it ends with `10`, the worker gets a request, an errand. This makes one in Python that notices when `main` has moved on:

```bash
pefleet extension new behind --watch --python
pefleet extension run behind --watch
```

```python
#!/usr/bin/env python3
# Watcher: the branch has everything that is on the branch it is meant for, such as main. This does not fetch.
# pefleet-needs: python3
import os, subprocess, sys
def git(*words):  # with check=True, an error of git ends this with 1. pefleet calls that broken, never "fine"
    return subprocess.run(["git", *words], check=True, stdout=subprocess.PIPE).stdout.decode().strip()

if os.environ["PEFLEET_GOAL_STATUS"] == "done": sys.exit(0)  # its work may be merged already
target = os.environ["PEFLEET_GOAL_TARGET"]
commit = git("rev-parse", "--verify", "refs/heads/" + target)
behind = git("rev-list", "--count", "HEAD.." + commit)
if behind != "0":
    print("behind:" + commit)  # the key names the problem. A goal never gets an errand for the same key twice
    print(f"Your branch lacks the last commits of {target} ({behind}). Merge {target} into it, and run the tests.")
    sys.exit(10)  # the worker gets everything after the first line
```

It looks at your local `main` and fetches nothing, so if you work with `origin/main`, look at that one after a `git fetch`. If you are on `main` yourself, there is nothing to find. On another one in the main checkout, name it, because [it is compared with itself otherwise](#trying-one): `pefleet extension run behind --watch --base main`.

**The first line of the output is the key, and the rest is the request.** A watcher runs again and again, every 5 minutes by default, and finds the same problem each time. The key tells pefleet that it is the same one: a goal never gets an errand for a key twice. So put into it what makes the problem a new one. Here, this is the commit of `main`, and each new commit there leads to another errand. If that is too often for you, ask for `int(behind) > 20`. Watchers also run for a goal that is done, until `pefleet clean`. This one ends with `0` then, because a merge of its work would look like news on `main`.

To use it, name it in a gate: `"watch": ["behind"]`.

## Try it on a real goal, and without pefleet

`pefleet extension run no-todo --goal search` runs it in the worktree of the goal `search`, as pefleet would now. [Trying one](#trying-one) says what differs from a real run.

An extension is only a program that reads variables, so you can also call it yourself, for example in a test of your own. Make a small repository for that:

```bash
check=$PWD/.pefleet/extensions/no-todo
cd "$(mktemp -d)" && git init -q && git commit -q --allow-empty -m begin
echo "TODO: later" > a.txt && git add a.txt
PEFLEET_GOAL_BASE=HEAD "$check"; echo $?
git rm -q -f a.txt
PEFLEET_GOAL_BASE=HEAD "$check"; echo $?
PEFLEET_GOAL_BASE=nothing "$check"; echo $?
```

This says `10`, then `0`, and at the end a number that is no answer, because an error must not look like "fine". Set every variable that your check reads. pefleet always sets all of them.

## Share it

A set of extensions is a git repository with the programs at its top. To use one of somebody else, clone it into a directory of its own:

```bash
git clone https://example.com/alice/pefleet-checks .pefleet/extensions/alice
```

**Read it before you use it.** The programs run with your permissions. After that, their names begin with that of the directory: `"checks": ["alice/no-todo"]`. Choose a name that does not come with pefleet. A file `github/ci` of yours takes the place of [the shipped one](#shipped-watchers) in every goal.

What you have cloned never changes by itself. To update it, look first:

```bash
git -C .pefleet/extensions/alice fetch
git -C .pefleet/extensions/alice diff HEAD FETCH_HEAD
```

This shows what is new, and the programs are still the old ones. If you agree, use it:

```bash
git -C .pefleet/extensions/alice merge --ff-only FETCH_HEAD
```

A `git pull` would do this in one step, and a daemon that runs would use programs that nobody has looked at. If the merge is refused, you have changed something in the clone, or the author has rewritten their commits.

For a whole team, copy the files into `.pefleet-project/extensions/`, also those that you have written yourself, and commit them. Copy only the files: the `.git` of a clone would make a submodule out of it, and `allow` refuses that. Delete them from your own `.pefleet`, because [yours win](TEAM.md#what-wins). Then everybody sees each change with [`pefleet allow`](TEAM.md#sharing-with-a-team) before it counts.

A [review tool](GATES.md#connecting-another-tool), in which a person comments on the work at a gate, is an extension too, with variables and exit codes of its own.

## Examples to read

Read these scripts in this order. They are in [`examples/extensions/`](../examples/extensions). pefleet comes with the same in [Rust](#shipped-extensions-in-rust), and the same tests run both, so an example does what the shipped one does.

1. [`suite/ran`](../examples/extensions/suite/ran) compares a file in `PEFLEET_GOAL_STATE` with the commit that the goal has now.
2. [`trunk/merged`](../examples/extensions/trunk/merged) uses all answers but `30`, and asks git a question that has three answers: yes, no and an error.
3. [`github/screenshots`](../examples/extensions/github/screenshots) asks another service, which can fail, and has settings.

For a condition of a gate, read [`gate/docs`](../examples/extensions/gate/docs), and [what is special about one](GATES.md#conditions-of-your-own). The examples are not part of the installation. If you copy one, give it another name than the shipped one has, or yours takes its place in every goal.

`trunk/land` changes something. It shows how much care that takes, and is no example for a beginning.

## Shipped extensions in Rust

All shipped extensions are written in Rust. Yours can use any language. pefleet starts each one the same way, by running an executable file.

Each shipped file, such as [`extensions/trunk/land`](../extensions/trunk/land), says what the extension needs and what it changes. Its last comment points to the [source](../crates/pefleet-extensions/src/land.rs). It calls `extensions/start`, which finds the shared program `pefleet-extensions`. The names, settings, output and exit codes stay the same.

**To change what one does,** look for a setting first. Otherwise, write an extension of your own that calls it, and name yours in the pipeline. This one sends no errand on a Friday:

```bash
#!/usr/bin/env bash
# .pefleet/extensions/conflicts-not-on-friday
# pefleet-needs: gh
[ "$(date +%u)" -ne 5 ] || exit 0
exec "$PEFLEET_DIR/extensions/github/conflicts"
```

A copy of the small file works too, but has nothing in it that you could change. If you have a copy of the old script in your `extensions/`, it goes on working and takes the place of the shipped one, as before.

If an extension ends with `pefleet-extensions is missing`, its program is not where it should be, and the extension counts as broken. The message says what to do. The [documented ways to install](INSTALL.md#install) all bring the program.

## Checks

A check looks at the result of a step after the worker has declared completion.

```json
{ "name": "impl", "prompt": "Implement the design.",
  "checks": ["tests", { "run": "docs/links", "on_fail": "warn" }] }
```

Each name is an executable file in `$PEFLEET_HOME/extensions/`, one of the [project](TEAM.md#sharing-with-a-team), or one that comes with pefleet. `add`, `adopt` and `check` refuse one that does not exist or is not executable.

```bash
#!/usr/bin/env bash
# .pefleet/extensions/tests
out=$(make test 2>&1) && exit 0
echo "The tests fail:"; tail -30 <<<"$out"; exit 10
```

This one gives every failure to the worker, also if `make` is missing. That is fine where the worker can see and repair the same thing.

### Check history for private text

If you commit a private name and delete it in the next commit, anyone who gets both commits can still read it. The optional `changes/private-history` check looks in each commit before you publish. It runs locally and never fetches, changes history or pushes. [Put it before the work that publishes](PIPELINES.md#before-publishing-a-branch). No shipped pipeline enables it.

1. In a private directory outside the repository and shared state, create a regular file that only you can read or write (directory mode 700, file mode 600, no symlink, at most 1 MiB). Use a trusted account and machine. Another program running as you can read it too.
2. Write a JSON object like the one below. In your local `pefleet.conf`, put only its absolute path, for example `PEFLEET_PRIVATE_HISTORY_FILE='/absolute/path/to/policy.json'`. Other extensions can see that path. Keep the words and exceptions out of shared settings, shell commands, logs and messages to agents.
3. On a clean branch, try `pefleet extension run changes/private-history --base main` privately, replacing `main` with the intended base. Check the reported comparison first. The command can show branch and untracked file names. Comparing a branch with itself checks no commits.

This example uses a made-up word:

```json
{"version":1,"patterns":["ORBIT"],"allow":[]}
```

List one or more distinct literal strings. Spaces count. Blank strings, NUL and line breaks are invalid. The check looks for the exact UTF-8 bytes, including case, anywhere in each message line (subject, body and trailers), changed path and added line. It checks both names of a rename and treats the destination as new. It checks deleted paths but skips removed lines. Text split over lines, encoded differently or absent from the list can escape detection.

The range is everything reachable from the checked-out commit except the goal's starting commit and its ancestors. The start must be an ancestor, and the goal branch, if set, must point to the checked-out commit. A merge brings in side commits too. Comparing with each parent can flag text again at the merge. Check any unpublished work already in the base separately. Only Git objects count. This excludes working edits, author details, tags, LFS payloads and files inside submodules.

**When it stops**, a match parks the goal (20). The message gives the commit ID, kind, pattern number and byte position, plus the line where applicable. Numbers start at 1. It omits the word, path and surrounding text. Inspect the commit privately. For a real leak, stop publication. A later deletion leaves the earlier commit readable. Invalid settings, missing history, shallow or partial clones and Git errors stop the check as broken (1). Use a complete local repository. A single Git answer over 64 MiB also fails. Long histories can hit the [extension timeout](#what-you-can-rely-on).

**Allow one occurrence.** Suppose ORBIT is an internal name but you have verified that a heading in an astronomy lesson means the orbit of a planet. Add this entry to `allow` in the same local file, replacing the sample ID with the full lowercase commit ID:

```json
{"pattern":"ORBIT","commit":"0123456789abcdef0123456789abcdef01234567","kind":"added","path":"lesson.md","line":4,"byte":1}
```

Use the exact listed pattern. For `added`, use the file's line number in that commit. For `message`, omit `path` and count from the subject, including blank lines. For `path`, omit `line`. Paths are exact, relative to the repository root, with no wildcards. A path outside UTF-8 can be checked but cannot have an exception. Count bytes from the start of the line or path, excluding the diff marker. The exception applies on every retry of that commit. Other occurrences, even on the same line, still stop the check. An exception leaves the text visible in Git.

After checking what the remaining checks may do, use `pefleet accept ID` to retry a parked goal. `pefleet done` skips checks.

### Reporting a reason for a stop

A check that exits with 20 can optionally tell [insights](REPORTS.md#why-goals-stopped) which safeguard applied. If `PEFLEET_CHECK_OBSERVATION_DIR` is set and nonempty, create one empty directory under it before exiting. Its name must be `changes_after_approval`, `approval_unknown`, `conflict_resolution_unproven`, `rejected_work` or `foreign_commits`. Use only a reason that the check established itself. Leave the directory alone if none fits. Ignore failures and keep the same message and exit code.

The parent directory belongs to one run. Missing or conflicting observations leave the general `check_person` reason. The observation cannot grant approval or change the outcome.

### Exit codes

| Exit code | Meaning | After a check | After a [watcher](#watching-goals-that-wait) |
|---|---|---|---|
| `0` | Fine | pefleet goes on | Nothing happens |
| `10` | The worker has something to fix | It gets the output, once. If the check fails again, pefleet parks the goal, or goes on with a warning if `on_fail` is `warn` | It gets an **errand**. The first line of the output is the key, the rest is the request |
| `20` | A person has to decide | The goal is parked with the output as the reason | You are notified once |
| `30` | Cannot tell yet | pefleet asks this check again in the next round, but not the ones before it. It parks the goal after 10 rounds | pefleet looks again at the next interval, however often |
| Other, or `10` without a text | The program itself is broken | The goal is parked, and the worker gets nothing. If it ended with another code, the reason has that code, the file, and the last lines of the standard error, or of the standard output if there is no other | You are notified once. The same goes for `10` without a key or a request |

You are notified again about `20` or a broken watcher only after the watcher has answered `0` or sent an errand, or at another gate.

### What you can rely on

[What stays stable](STABILITY.md) says what does not change before 2.0. This is how it works now, and what that means for an extension:

- The exit codes keep their meaning. Variables and settings can be added, but are not renamed. A variable without a value is empty and not missing.
- An extension runs at the top of the goal's worktree, without standard input and with your permissions. Without worktrees, it runs where the worker started, which can be a subdirectory. A path for git that begins with `:/`, such as `:/src/`, is right in both cases.
- The first 4,000 characters of the standard output are the message. Control characters are taken out.
- It can be run again for the same work, for example after the daemon was stopped. If it changes something, the second run must do no harm.
- **Not promised:** the texts of pefleet, the form of `queue.json`, the transcript, which belongs to the agent, and files in `.pefleet` other than `PEFLEET_GOAL_STATE`.

A check that runs longer than `PEFLEET_EXTENSION_TIMEOUT_SECS` is stopped and counts as `30`. `accept` runs checks too, and `done` does not. The full output of the last run is in `$PEFLEET_HOME/extension-logs/`. If a check passes and prints something, the first line goes to the log, and so does that of any check whose answer nobody needs any more.

### Variables

Checks and watchers get these variables, and every `PEFLEET_*` setting, including your own from `pefleet.conf`:

| Variable | Meaning |
|---|---|
| `PEFLEET_GOAL_ID`, `PEFLEET_GOAL_BRANCH` | The goal and its branch |
| `PEFLEET_GOAL_WORKTREE`, `PEFLEET_GOAL_WORKDIR`, `PEFLEET_GOAL_REPO` | The worktree, the directory the worker started in, and the main checkout |
| `PEFLEET_GOAL_BASE` | The commit the branch started from |
| `PEFLEET_GOAL_STATE` | A directory for files of this goal outside the repository |
| `PEFLEET_GOAL_TARGET` | The branch the work is meant for, as in `{{target}}`. Empty if there is none |
| `PEFLEET_GOAL_PULL_REQUEST` | The address of the pull request that the goal [works on](WORKTREES.md#working-on-a-pull-request-that-exists), from `add --pr`. Empty if it opens its own |
| `PEFLEET_GOAL_REJECTED_BASES` | The goals that were rejected after this one had started from their work, directly or through another goal. One per line: the ID, a blank, and the commit with that work. It stays when that work has landed or is no longer in the branch, so ask git. Mostly empty |
| `PEFLEET_GOAL_STATUS` | The [status](CONCEPTS.md#goal-status) of the goal. `park` means that a person runs the check with `accept` |
| `PEFLEET_GOAL_TRANSCRIPT` | The transcript of the worker, if there is one |
| `PEFLEET_STEP`, `PEFLEET_STEP_ATTEMPT`, `PEFLEET_STEP_STARTED_AT` | The step, how often it has been started, and when (epoch seconds). For `watch_checks`, the time is that of the errand. At a gate, so for a watcher or a [condition](GATES.md#conditions-of-your-own), the step is the gate, but the time is still that of the last work step, or empty if there was none. It is not the `since` that a [verdict](GATES.md#gate-verdicts-from-other-tools) needs: take that from `pefleet gates` |
| `PEFLEET_STEP_COMMIT` | The commit at which the goal reached the step. After a gate, that is the one that was approved. Empty for the first step |
| `PEFLEET_STEP_REPAIR` | `1` during work repeated before review after a [repair request](PIPELINES.md#return-to-implementation), otherwise empty. Here `suite/ran` requires the exact revised commit even if trees match. |
| `PEFLEET_STEP_APPROVED_BY` | Who opened the last gate that the goal has passed: `person`, `verdict` for a [verdict from another tool](GATES.md#gate-verdicts-from-other-tools) and for a yes of the person in [`inbox`](OPERATING.md#yes-and-no-at-a-gate), `conditions`, or `follower` for a gate that opened [after the merge](OPERATING.md#gates-that-open-after-the-merge). Empty before the first one |
| `PEFLEET_ERRAND_KEY` | The key of the errand while `watch_checks` run, otherwise empty |
| `PEFLEET_PROGRAM` | The path of the pefleet that runs this. Call this one, because another version can be in the `PATH`. Trackers and followers get it too |

### Lines about the extension itself

An extension can say two things about itself in comments that begin with `#`. They have to be among its first lines, within 4,096 bytes. Both are optional, and work for checks and watchers.

**`# pefleet-needs: jq gh`** names programs that not everybody has. If one is not in the `PATH` of pefleet, the extension is not started and counts as broken. Otherwise it could go on without the program and say that all is fine. `pefleet doctor` says so before a goal starts, and for `gh` also if it is not logged in. Where `PEFLEET_GH` is set, `gh` means the program named there. Write only names, with blanks between them, or whole paths.

If it uses something that older versions of pefleet do not have, add the version: `# pefleet-needs: jq pefleet>=0.7`. What counts is the version that runs it. A daemon keeps its version until you restart it.

**`# pefleet-changes: sends a mail`** says that it does more than look. `extension run` then refuses it without `--for-real`. Without such a line, it is simply run. Of those that come with pefleet, `github/merge-stack`, `github/project-status`, `github/project-close`, `github/release-receipt`, `trunk/land`, `github/pr`, [`github/ask-again`](#asking-for-another-review), [`github/merge`](OPERATING.md#merging-what-you-have-allowed), and `github/comments` with [its check and helper](OPERATING.md#comments-on-your-pull-requests) have one. If you have made your own copy of them, or call them from a program of yours, add the line.

### Trying one

```bash
pefleet extension run tests
pefleet extension run ./my-check
pefleet extension run tests --goal search
pefleet extension run behind --watch
```

The first one runs an extension by its name, on your branch and what is not committed there, and the second one any file. The third runs it as the goal `search` would see it now, and the last one as a watcher.

The command says how the program ended, what it wrote, and what pefleet would do then. It ends with the answer: `0`, `10`, `20` or `30`, or `1` if the program is broken. So a script can use it too. Nothing in the queue, the logs and the state directories changes. **But the program runs for real, with your permissions and without a sandbox**, so read one that somebody else wrote before you try it.

- **What it is compared with:** the place where your branch has left `PEFLEET_BASE`. By default, this is the branch of the main checkout. So if you have switched the main checkout to a branch of yours, that one is compared with itself, and only what is not committed is left. Name the other one then: `--base main`. `PEFLEET_GOAL_TARGET` is the branch that it is compared with.
- **New files:** git does not show a file in a difference before you have used `git add`. The output names such files. In a goal, everything is committed.
- **`PEFLEET_GOAL_STATE`** is a directory only for this run, with `--goal` a copy of the real one. So use this variable, and no path that you have built from `PEFLEET_HOME`. If the program has written there, the directory stays, and the output names it.
- **With `--goal`,** the worktree and the transcript are the real ones. `PEFLEET_GOAL_STATUS` is always `running` for a check and `gate` for a watcher.

### While a check runs

A check runs beside the rounds: while it runs, the daemon goes on with the other goals. Checks of different goals can run at the same time. Give a check that must not run beside another one, such as a test suite that uses a fixed port, an exclusive name:

```json
{ "name": "impl", "prompt": "Implement the design.",
  "checks": [{ "run": "tests", "exclusive": "suite" }] }
```

Of the checks with the same exclusive name, only one runs at a time, whichever goal it belongs to. The others wait until it has ended, also while a check that has lost its pefleet and does not end waits for a person. The name is a word of your own, apart from the names of resources. It works the same in `watch_checks`. `pefleet tick` and `accept` wait for the checks that they run, and `accept` refuses a check whose exclusive name the check of another goal uses.

**The answer stands for the work that the check saw.** pefleet compares the branch of the goal and the commit in its worktree with those from the time when the first check began. If they differ, because the worker went on or a check made a commit, no answer counts, and the checks begin again in the next round. The third time, the goal is parked. So a check must not commit. If git does not name these commits any more, that counts as `30`. Without worktrees there is nothing to compare. If a check leaves files that git does not ignore, its answer counts and the log has a warning, unless the worker has been active meanwhile. With `PEFLEET_REQUIRE_COMMIT=0`, such files do not matter.

Meanwhile:

- `done` and `reset` take effect at once, and the answer does not count any more. The check itself goes on until it ends or reaches its time limit. Until then, the goal keeps its resources and does not start again.
- The same goes for `reject` during the checks of an errand.
- The worker may still notice a problem and ask for a human decision. pefleet parks the goal as soon as it sees that, whatever the answer is. An errand ends. The check goes on as after `done`.
- `rm`, `clean`, `continue` and `accept` refuse the goal. Try again when the check has ended.
- `stop` ends the check, and the next daemon starts it again. If pefleet is killed, the check goes on by itself. The rounds of the next daemon leave the goal alone until the check has ended, and then run the check again. After the third time, the goal is parked. It is also parked if the check is still there a minute after its time limit, because pefleet does not end a program that another process has started. This can also be a program that the check has left in the background. The reason names the process group and a file in `$PEFLEET_HOME/check-runs/`, and `lsof` shows who uses that file. End that program, or delete the file if it does no harm. Then pefleet takes the check as ended. A check that `accept` has started is not run again by itself. The goal stays parked, so use `accept` once more.

## Watching goals that wait

A goal can wait at a gate for days. Meanwhile its pull requests can get conflicts, or their CI can fail. A gate can name [watchers](#a-watcher), programs that notice such things, and the worker then fixes them while the goal goes on waiting.

```json
{ "name": "await-review", "type": "gate", "watch": ["github/conflicts", "github/ci"], "watch_checks": ["github/pr"] }
```

A watcher is found, run and limited in time like a [check](#checks), and gets the same [variables](#variables). `PEFLEET_STEP` is the gate. pefleet runs the watchers of a goal every `PEFLEET_WATCH_SECS` while it is stopped at the gate. It also does so when the goal is done, until it is [cleaned up](WORKTREES.md#cleaning-up) or its worktree is gone, with the last gate the goal passed. Some watchers [come with pefleet](#shipped-watchers), and you can write your own.

To stop the watchers of one goal for a while, a person [pauses](OPERATING.md#pausing-a-goal-at-its-gate) it with `pefleet pause ID`. A watcher that runs at that moment sends nothing.

The [table above](#exit-codes) says what its exit codes mean.

The **key** names the problem, for example `conflict:` and the commits involved. A goal never gets an errand for the same key twice, not even after a failure, a rejection or a `reset`. If the key comes up again, you are notified, once. NOTE in `list` then has the first line of the request, and `request` under [`watching`](REFERENCE.md#queuejson) in `queue.json` the whole text. The keys of all watchers of a goal share one list, so start them with what they are about.

```bash
#!/usr/bin/env bash
# .pefleet/extensions/conflicts
git fetch -q origin main || exit 30
git merge-tree --write-tree HEAD origin/main >/dev/null
case $? in 0) exit 0 ;; 1) ;; *) exit 30 ;; esac
echo "conflict:$(git rev-parse HEAD origin/main | cut -c1-12 | tr '\n' ' ')"
echo "Your branch conflicts with origin/main. Merge origin/main into it and resolve the conflicts."
exit 10
```

While the worker is on an errand from a watcher (one for [a card](OPERATING.md#asking-the-worker-for-a-card) or [a question](GATES.md#asking-the-worker-something) changes nothing, so it needs no commit, runs no `watch_checks` and holds no resources):

- The goal stays at its gate, or done. `list` shows the errand.
- The errand is complete under the same conditions as a step: a declaration, everything committed, and the right branch. Then the `watch_checks` run, with one chance to fix each. The worker may push and switch branches if an earlier step was allowed to. [What a worker reads](PIPELINES.md#what-a-worker-reads) says what else is in the request. The timeout is that of the goal.
- The errand holds the resources of the goal and of the last work step. If they are not free, or `PEFLEET_MAX_ERRANDS` errands are open, the watcher is asked again once there is room. Errands do not count towards `PEFLEET_MAX_PARALLEL`.
- If the errand stalls, times out, fails its checks or needs a person, it ends. You are notified, and `list` keeps the reason. The goal is not parked.
- `approve` is refused, because the result may still change. An approving verdict file waits until the errand has ended, and then takes effect, whether the errand succeeded or not. One that names a [`commit`](GATES.md#gate-verdicts-from-other-tools) does not count any more if the errand has made another.
- `reject`, `done` and `reset` cancel the errand. So does a rejecting verdict file, unless it names a `commit` and the errand has made another by then. pefleet cannot interrupt the worker, so it may still be busy with it for a while. The request for the next step tells it to stop.
- `rm` is refused, and `clean` keeps the goal.

A goal is not watched while its worker is busy or sits at a dialog. If the worker is gone, or its terminal does not answer, `list` says so.

It is not watched either if its worktree is gone, or without worktrees the directory in which its worker started, because its watchers would run there:

- **At a gate,** also at one without watchers, you are notified once. The text says what is gone and how to put it back. If it is there again, the watchers go on.
- **If the goal is done,** nothing is left to do. What its watchers have said before is dropped, and `inbox` does not show it any more. The daemon does not stay for such a goal.

### Asking a person

An extension can ask you something in [`pefleet inbox`](OPERATING.md#everything-that-needs-you-in-one-place) and act on your answer itself. All of this [can still change](STABILITY.md#not-yet).

```bash
#!/usr/bin/env bash
# Watcher: asks before it deletes the preview of a goal.
# pefleet-needs: jq pefleet>=0.14
# pefleet-changes: asks a person, and deletes the preview
name=preview-$(cksum <<<"$PEFLEET_GOAL_ID $PEFLEET_GOAL_BASE" | cut -d' ' -f1)  # of its own for each goal
waits() { echo "A question about the preview waits in pefleet inbox."; exit 20; }
state=$("$PEFLEET_PROGRAM" card --state "$name" | jq -er .state) || exit 1
case $PEFLEET_GOAL_STATUS/$state in
  done/none | done/open) ;;  # the question has ended with the goal
  */none)
    jq -n '{title: "Delete the preview?", about: "It shows the last commit of the goal.",
      decide: "May I delete it?", recommend: "Yes. It was last opened a week ago.",
      unsure: "Somebody may have kept the address.", options: ["Delete it", "Keep it"], yes: 1}' |
      "$PEFLEET_PROGRAM" card "$name" --to team/preview --with "$PEFLEET_GOAL_ID" - || exit 1
    waits ;;
  */open) waits ;;
  */answered | */taken)
    answer=$("$PEFLEET_PROGRAM" card --take "$name" --to team/preview) || exit 30  # taken back a moment ago
    case $(jq -r '"\(.fit) \(.option)"' <<<"$answer") in
      "now 1") ./delete-preview >&2 || exit 1; did="Deleted it." ;;
      "now 2") did="Kept it." ;;
      null*) exit 30 ;;  # the queue cannot be read at the moment
      *) did="Did nothing. I understand only the options, and only until the goal is done." ;;
    esac
    "$PEFLEET_PROGRAM" card --close "$name" --say "$did" || exit 30 ;;  # there is a later answer
esac
```

- **`card NAME --to PROGRAM FILE`** asks. Programs can keep their existing action fields (`title`, `about`, `decide`, `recommend`, `unsure`) or supply the complete [decision fields](OPERATING.md#writing-a-card). A lifetime binding with `--with` supplies no purpose. `PROGRAM` is the name of the extension. `pefleet wait` says nothing about the answer, and no agent gets it by accident. This is no protection: every program of your user can pass the same name.
- **`--with ID`** lets the question end with a goal: when the goal is done or no longer in the queue, nobody is asked any more. An answer that nobody has read stays. Only the ID counts, so a later goal with the same ID is the same one here.
- **`NAME` belongs to the whole queue,** so a watcher needs another one for each goal, as above. Otherwise it reads the answer about another goal. While a question is open, the same name with another program or goal is refused.
- **`card --state NAME`** prints `state`, `with`, `asked_at`, `answered_at` and `taken_at` as JSON, and never what the answer says. It changes nothing.

| `state` | Meaning |
|---|---|
| `none` | There is no such question |
| `open` | Nobody has answered. This can stay so for a while after the goal is done, although `inbox` does not show the question any more |
| `answered` | There is an answer that the program has not read |
| `taken` | The program has read it |
| `closed` | The question was closed in the last 30 days. After that, it is `none`. If you must never ask twice, keep a note in `PEFLEET_GOAL_STATE` |

- **`card --take NAME --to PROGRAM`** prints [the answer](OPERATING.md#reading-an-answer), and from then on the person cannot take it back. The program gets it again each time, because what it has to do can fail or have to wait. So doing it twice must do no harm. `taken_at` says when it has read the answer before. If `fit` is `over`, the goal has ended meanwhile.
- **The person can still write a text after that,** such as "stop". It is the last answer then, and `state` is `answered` again. Look once more right before something that cannot be undone, and expect a text where you have offered options.
- **You have to tell the person that there is a question.** Asking and closing print nothing and send no notification, because what an extension prints is its answer. End with `20` and a fixed sentence, as above. pefleet passes it on once.
- The answer of an agent is judged by that agent. This one is not, so `decide` has to say exactly what your program does.
- `pefleet extension run` needs `--for-real` because of the line `pefleet-changes`, and then really asks. Without `--goal`, the goal is made up, and `--with` is refused.

### If the worker is gone

Without its worker, a goal is not watched, unless you set `PEFLEET_ERRAND_NEW_WORKER=1`. This is off by default, because an errand of a pipeline with pull requests may push, and pefleet cannot tell a worker that you have closed from one that was lost. With it:

- The watchers of a goal at a gate run without a worker too. Only if one of them finds something to fix, a new worker starts, in the same worktree, and gets the errand. The goal stays at its gate. You are notified, because you may have closed the old one on purpose.
- The new worker has a new session. It is told that the work is not its own, what the goal is, which commits belong to it, and where its notes are. It does not get your earlier feedback, or what the old worker knew.
- Afterwards it stays, as the old one would have. It gets the next errand or your feedback, and `clean` closes it.
- **If an errand with a new worker fails, no other one starts while the goal is at this gate,** unless a worker has done an errand there since. Otherwise a worker that cannot run would be started again for each new commit. `list` says so. After a rejection, the next step gets a worker in any case.
- **No worker starts while the worktree has uncommitted changes,** because they may be yours. You are notified once, and the watcher is asked again. With `PEFLEET_REQUIRE_COMMIT=0`, they do not matter. Without worktrees, pefleet does not look for them, and the worker starts in the directory of the goal, which can be your own checkout.
- You can also [ask for a card](OPERATING.md#asking-the-worker-for-a-card) at a gate or while a goal is parked. The worker may push nothing. If a parked goal would need worktree setup, the errand fails without running that command. Write the card yourself in that case.
- `PEFLEET_MAX_ERRANDS` counts this errand like any other. If `stop` comes in the middle of the start, the errand has failed. If pefleet is killed then, the next daemon says so, and until that runs, `approve` is refused.
- A goal that is done gets no new worker. To end the watching there, you can close its worker.

### Merging in order

[`github/merge-stack`](OPERATING.md#waiting-for-a-stack-to-be-ready) belongs on a review gate after `github/pr`. It asks separately for permission, then checks one candidate per poll and reports completion or a stop with `20`. It sends no errands. It requires the real gate and goal state, so `extension run` on a copy cannot authorize or perform a merge. Leave the private `merge-stack` directory in the goal state alone until you have checked any outstanding request.

### Shipped watchers

| Watcher | Sends an errand when | Looks again later while |
|---|---|---|
| `github/conflicts` | an open pull request of the goal conflicts with its base. A new commit on either side makes it a new problem | GitHub is still computing whether it can be merged |
| `github/ci` | a check failed on an open pull request. Cancelled runs do not count. A new commit on the pull request makes it a new problem | any check on an open pull request is still running |
| `github/comments` | somebody whom you have listed has [commented](OPERATING.md#comments-on-your-pull-requests), or you have decided what to do about it | somebody has written in the last 5 minutes, or other proposals wait for an answer |

After a merge in a stack, `github/conflicts` asks you to check an open pull request above it if it still targets the merged branch or its diff has grown sharply. It sends no conflict errand then. Check the base on GitHub and compare the diff with the intended change. If the branches need updating, start with the lowest open one and work upwards.

For the comparison, `github/pr` records additions plus deletions as `diffLines` in `prs.json`. If a diff triggers a warning after a merge, another check keeps the earlier count for that branch and pull request. Otherwise it updates the count. A warning needs at least twice as many changed lines and at least 100 extra lines. A large intended change can trigger it too. Older files without a count still allow checks for stale bases and conflicts.

Another one, [`github/ask-again`](#asking-for-another-review), sends no errand, but asks you a question. No shipped pipeline has it.

`github/unpushed` sends no errand either. It tells you once when the branch of the goal, or the local branch of one of its pull requests, has commits that none of its pull requests has, and NOTE in `list` says how many, at the gate and after the goal is done: `github/unpushed: 2 commits on pefleet/x are on none of the goal's pull requests`. The rules of a goal may forbid the worker to push, so it never asks the worker to, and pefleet pushes nothing. The note goes away once the commits are pushed. It asks GitHub nothing and does not fetch: it compares with the heads in `prs.json` and with the remote branches that git knows here, so a push from another machine shows only after a fetch. Commits that came from the branch that the work is meant for, or from before the goal began, do not count. After a split, the segments have commits of their own, so a commit of the goal counts as there once a pull request has had the same files, as for `split/check`. Closed pull requests count for nothing. After an errand, it looks again only at the next interval. **It cannot tell a rewritten pull request:** if somebody has rebased or force-pushed one elsewhere and git here has fetched that, the old commits of the local branch count as missing until the local branch is reset to the new one or the goal is cleaned up.

For [selecting fixes in inbox](OPERATING.md#comments-on-your-pull-requests), the shipped helper `github/proposal choices` reads a JSON request on standard input. It lists compatible changes locally or verifies selected proposals against the current pull request. It writes no cards and makes no changes on GitHub. A selected option carries an opaque `selection_v1` value through `card --take NAME --to PROGRAM` so the reader can compare the proposal again.

All look at the pull requests in `prs.json`, which the check `github/pr` writes to the state directory of the goal. Merged and closed ones are left alone. For the first two, all pull requests with the same trouble go into one errand and one key, so if one of them is merged, closed or recovers, the rest counts as a new problem too. Without that file there is nothing to watch. The gates of `full-pr` and `quick-pr` have the first two, and `github/unpushed`. Add `github/comments` yourself. For a gate of your own:

- An earlier step needs the check `github/pr` and `push`, and also `any_branch` if the work is split into several branches.
- Put `github/pr` into `watch_checks`. It makes sure that the fix was pushed, and updates `prs.json`. During an errand it accepts a pull request that you have closed, so that the worker does not open another one. It leaves out pull requests from forks, unless the fork is a git remote of the repository.
- For a goal that [names its pull request](WORKTREES.md#working-on-a-pull-request-that-exists), `github/pr` asks GitHub about that address only, and writes only that one into `prs.json`. It parks the goal (`20`) if there is no such pull request, if it is in a repository that is no remote here, if it comes from another branch than the goal's, if it goes into another branch than the target, if it is closed outside of an errand, or if it was merged without the latest commits. It asks for a push (`10`) if the branch here is at another commit, and for the removal of a `segments.json`. All watchers, the follower and `github/merge` leave out every other address that `prs.json` may have.
- If there is a `segments.json`, put `split/check` before it. It makes sure that the commits of each branch are in the later ones too, and that [nothing got lost](PIPELINES.md#fixes-after-a-split). Without a `segments.json` it fails.
- For `github/comments`, put `github/answers` right before `github/pr`. An errand that only proposes must not commit, and `github/pr` would tell the worker to push what it has committed all the same. For all other errands, `github/answers` does nothing.

For a conflict, the worker merges the base into the lowest open branch and that branch into the ones above it. It never rebases. If the stack is too long for one request, you are notified instead. If a conflict needs a decision about behavior, it pushes nothing and you are notified. For a failed check, it finds the cause. It does not fix what fails on the base branch as well, but says so. The request contains the names and links of the failed checks and nothing else from them, because strangers can write into logs and descriptions.

`PEFLEET_GITHUB_CI_IGNORE` is an extended regular expression for the names of checks that do not matter, for example `^(coverage|review)`. It is empty by default, so all matter. If it is not valid, you are notified that the watcher is broken. **Ignore checks that can stay unfinished**, such as a status that waits for an approval. Until they end, `github/ci` reports no failure at all. If several checks have the same name, workflow and event, only the one that started last counts, as in `gh pr checks`.

`PEFLEET_GITHUB_RETRY_SECS` is for `github/conflicts`, and for [`github/mergeable` and `github/merge`](OPERATING.md#merging-what-you-have-allowed). GitHub works out whether a pull request can be merged only when somebody asks. If it is not ready, the watcher asks again after this many seconds, `2` by default. After three tries in all, it looks again at the next interval. `github/mergeable` tries five times, and then ends with `30`. `github/merge` asks this often whether a merge in the background is done. The waiting counts towards `PEFLEET_EXTENSION_TIMEOUT_SECS`. This setting [can still change](STABILITY.md#not-yet).

The watchers and the checks `github/pr`, `github/answers` and `github/screenshots` use the [GitHub CLI](https://cli.github.com/). It has to be logged in (`gh auth login`) for the user and in the environment that the daemon runs in, and to be allowed to read pull requests, checks and commit statuses. `github/comments` also has to write comments and reactions, and to ask for reviews, which `github/ask-again` does too. The login that `gh auth login` creates in the browser is enough. Others report that fine-grained personal access tokens cannot read checks. We have not tried them. For GitHub Enterprise, log in to its host.

If GitHub cannot be asked, or the answer is not as expected, the watchers look again at the next interval and tell nobody, even if `gh` is logged out. The last answer is in `$PEFLEET_HOME/extension-logs/<goal>.github.conflicts.out`, `<goal>.github.ci.out` and `<goal>.github.ask-again.out`.

### Retrying failed jobs

If a download fails because the connection broke, the worker can give the reason and the failed jobs without changing the code. To let pefleet retry them, put the workflows you trust in your own `pefleet.conf` and restart the daemon. For example, `PEFLEET_GITHUB_CI_RETRY_WORKFLOWS="github.com/owner/repo/12345"` names one workflow by its numeric Actions ID. Separate entries with spaces. There is no wildcard. A project cannot set this. Leave it empty to disable new requests.

**Review the workflow and its dependencies first, and again after edits.** GitHub can also run dependent jobs. These can use minutes or publish something. The login needs permission to rerun jobs. Use the shipped `github/ci` watcher with `github/pr` last in `watch_checks`, as in `quick-pr` and `full-pr`.

The worker must explain a network failure or a flaky test unrelated to the change that passed locally. It writes the answer in the goal state and declares completion. The check verifies the open pull request, local and remote commits and current first attempt again. Only one failed run on the same repository's branch qualifies. All failed jobs must match, with successful counterparts on the current base. Account limits, failures on the base and doubtful cases need you. The worker should never start the retry itself.

Use a matching `origin` remote and list `github/pr` only once. The base must have a successful push run of the same workflow. Multiple matching runs, a retargeted pull request or an incomplete list of runs, jobs or annotations leave the decision to you. The extension reads up to 100 entries per list.

Look for the request and reason in the CHECK log. The watcher follows the run while it can still watch the goal. Success needs no answer. A second failure brings you the first explanation and the new failure. If the result is unclear, inspect the run on GitHub before doing anything by hand. A push or a manual retry can race the final check.

One queue allows one request per repository and full commit across all goals and workflows. It reserves that request before sending. Even an interrupted send uses it up. Keep `$PEFLEET_HOME/ci-retry` intact across restarts and goal removal. It stores job names, reasons and run details for up to 1024 commits. When full it asks you to handle further retries yourself. Other queues and manual runs do not share this limit.

### Asking for another review

After a push, a review can be left behind: alice has approved an older commit, or wanted changes that are there by now, and nothing on GitHub asks alice to look again. The watcher `github/ask-again` finds these people, and asks you in [`pefleet inbox`](OPERATING.md#everything-that-needs-you-in-one-place) with one question for each pull request. `y` asks them for another review, on GitHub and with your login. `n` asks nobody until there is another commit. This [can still change](STABILITY.md#not-yet).

```json
{ "name": "await-review", "type": "gate",
  "watch": ["github/conflicts", "github/ci", "github/ask-again"], "watch_checks": ["github/pr"] }
```

Name it last, because an errand of the others leads to another commit. Like them, it needs the `prs.json` of `github/pr`.

- **Whom it finds:** people who may push to the repository, if their last review that is more than a comment is for another commit than the newest one, and nobody has asked them since. A review that was dismissed counts too. Bots, teams and you do not. Nor does an approval if only the base branch was merged in since. This needs the commits in your repository, and nothing is fetched for it. So after "Update branch" on GitHub, there is a question, and with the setting below a request.
- **Whom it leaves to `github/comments`:** somebody in `PEFLEET_GITHUB_COMMENT_PEOPLE` whose [comments](OPERATING.md#comments-on-your-pull-requests) on this pull request nobody has dealt with, if `github/comments` has looked at this goal. That one asks them itself after a change. An open question is closed, or goes on about the others. A comment is dealt with once it has your 👀 or its thread is resolved. After that, the person can be in a question again, also at the same commit. **This also holds if `github/comments` has given up,** for example because no round is left or GitHub has refused the reply, or if it is no longer at the gate: react with 👀 or resolve the thread yourself, or the person stays left out. If there are too many comments to read, nobody is left out.
- **When it asks:** once the checks have passed, as `github/ci` sees them, and not at the first look at a new commit. So it can take two intervals of `PEFLEET_WATCH_SECS` after a push. If a check fails that nobody will repair, there is no question, unless you name that check in `PEFLEET_GITHUB_CI_IGNORE`.
- **The question is about one commit.** It shows the subjects of the commits since the review. It is closed when there is another one, and a new one comes later. An answer to the old one asks nobody. It is also closed if nobody is left to ask. If you answer with a text, nobody is asked either.
- **Nobody is asked twice while the commit is the same,** even if somebody takes the request back. After another commit, or if the pull request was closed, it begins anew.
- **A request holds up [the merge with `github/merge`](OPERATING.md#merging-what-you-have-allowed)** until that person has answered, also if their old approval still stands. If you take the request back on GitHub, it can go on.
- With `PEFLEET_GITHUB_ASK_AGAIN=1`, it asks them without asking you. The exception is somebody with a thread on the pull request that is not resolved and that nobody has answered: that is still a question for you. Whom it leaves to `github/comments` is not asked here either. The default is `0`, and a project cannot set it.

The login needs the permission to ask for reviews. If GitHub refuses, the closed question in `inbox` says so, you are told once at a later look, and you have to ask there yourself. As with every watcher, nothing happens while the worker is busy or gone, [unless you have allowed a new one](#if-the-worker-is-gone). Your answer waits until then.

### Optional follower queries

The gate query `look` stays unchanged. The separate `waits` call reads JSON with `version` 1, `repo` and an array of distinct `urls`. Return version 1 and `facts`, one row per known URL with `url`, `state` (open, merged or closed), boolean `draft` and nullable boolean `answered`. Omit any row whose identity cannot be verified. The key is the full URL. The caller treats a failed call as missing evidence. No result can approve a gate.

The local-only `review-history` call receives a JSON object with `state`, the candidate goal directory. Return the reviewed `url` and `commit`, or null. Never contact a service or return review text.
