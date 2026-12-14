# Checks and watchers

## Checks

A check is a program of yours that looks at the result of a step after the worker has declared completion. If it finds something wrong, its output goes back to the worker.

```json
{ "name": "impl", "prompt": "Implement the design.",
  "checks": ["tests", { "run": "docs/links", "on_fail": "warn" }] }
```

Each name is an executable file in `$PEFLEET_HOME/extensions/`, or one that comes with pefleet. `add`, `adopt` and `check` refuse one that does not exist or is not executable. It runs at the top of the goal's worktree without standard input, and answers with its exit code:

| Exit code | Meaning | What pefleet does |
|---|---|---|
| `0` | Fine | Goes on |
| `10` | The worker has something to fix | Sends the output to the worker, once. If the check fails again, parks the goal, or goes on with a warning if `on_fail` is `warn` |
| `20` | A person has to decide | Parks the goal with the output as the reason |
| `30` | Cannot tell yet | Asks this check again in the next round, but not the ones before it. Parks the goal after 10 rounds |
| Other | The check itself is broken | Parks the goal. The worker gets nothing. If it ran, the reason has the exit code, the file, and the last lines of the standard error, or of the standard output if there is no other |

```bash
#!/usr/bin/env bash
# .pefleet/extensions/tests
out=$(make test 2>&1) && exit 0
echo "The tests fail:"; tail -30 <<<"$out"; exit 10
```

A check that runs longer than `PEFLEET_EXTENSION_TIMEOUT_SECS` is stopped and counts as `30`. All rounds wait while a check runs, so keep checks short. `accept` runs them too, and `done` does not. The full output of the last run is in `$PEFLEET_HOME/extension-logs/`. If a check passes and prints something, the first line goes to the log, and so does that of any check whose answer nobody needs any more.

A check can run more than once for the same result, for example after the daemon was stopped. If it changes something, the second run must do no harm.

**The answer stands for the work that the check saw.** pefleet compares the branch of the goal and the commit in its worktree with those from the time when the first check began. If they differ, because the worker went on or a check made a commit, no answer counts, and the checks begin again in the next round. The third time, the goal is parked. So a check must not commit. If git does not name these commits any more, that counts as `30`. Without worktrees there is nothing to compare. If a check leaves files that git does not ignore, its answer counts and the log has a warning, unless the worker has been active meanwhile. With `PEFLEET_REQUIRE_COMMIT=0`, such files do not matter.

While a check runs:

- `done` and `reset` take effect at once, and the answer does not count any more. The check itself goes on until it ends or reaches its time limit. Until then, the goal keeps its resources and does not start again.
- The same goes for `reject` during the checks of an errand.
- The worker may still notice a problem and ask for a human decision. pefleet sees that when the check has ended, and parks the goal whatever the answer is. An errand ends.
- `rm`, `clean`, `continue` and `accept` refuse the goal. Try again when the check has ended.
- `stop` ends the check, and the next daemon starts it again. If pefleet is killed, the check goes on by itself. The rounds of the next daemon leave the goal alone until the check has ended, and then run the check again. After the third time, the goal is parked. It is also parked if the check is still there a minute after its time limit, because pefleet does not end a program that another process has started. This can also be a program that the check has left in the background. The reason names the process group and a file in `$PEFLEET_HOME/check-runs/`, and `lsof` shows who uses that file. End that program, or delete the file if it does no harm. Then pefleet takes the check as ended. A check that `accept` has started is not run again by itself. The goal stays parked, so use `accept` once more.

If your check needs programs that not everybody has, name them in a line of their own among the first lines: `# pefleet-needs: jq gh`. If one is not in the `PATH` of pefleet, the check is not started and counts as broken. Otherwise it could go on without the program and say that all is fine. `pefleet doctor` says so before a goal starts, and for `gh` also if it is not logged in. Where `PEFLEET_GH` is set, `gh` means the program named there. Write only names, with blanks between them, or whole paths.

If your check uses something that older versions of pefleet do not have, add the version: `# pefleet-needs: jq pefleet>=0.7`. What counts is the version that runs the check. A daemon keeps its version until you restart it. The line works for [watchers](#watching-goals-that-wait) as well. Without it, the check is simply run.

**To try a check or a watcher**, you need no goal, no queue and no agent:

```bash
pefleet extension run tests                  # one in extensions/, on your branch and its uncommitted changes
pefleet extension run ./my-check             # any file
pefleet extension run tests --goal search    # as a goal would see it now
```

A branch is compared with the place where it has left `PEFLEET_BASE`. By default, this is the branch of the main checkout. If you work on your branch there, name the other one: `--base main`.

This says how the program ended, what it wrote, and what pefleet would do then. It ends with the answer: `0`, `10`, `20` or `30`, or `1` if the program is broken. Nothing in the queue, the logs and the state directories changes, because the program gets a state directory of its own, with `--goal` a copy. **But the program runs for real, with your permissions and without a sandbox**, so read one that somebody else wrote before you try it.

If your check does more than look, say so in a line among the first ones: `# pefleet-changes: sends a mail`. `extension run` then refuses it without `--for-real`. A check without such a line is simply run. Of those that come with pefleet, `trunk/land` and `github/pr` have one. If you have made your own copy of them, add the line.

Checks get these variables, and every `PEFLEET_*` setting, including your own from `pefleet.conf`:

| Variable | Meaning |
|---|---|
| `PEFLEET_GOAL_ID`, `PEFLEET_GOAL_BRANCH` | The goal and its branch |
| `PEFLEET_GOAL_WORKTREE`, `PEFLEET_GOAL_WORKDIR`, `PEFLEET_GOAL_REPO` | The worktree, the directory the worker started in, and the main checkout |
| `PEFLEET_GOAL_BASE` | The commit the branch started from |
| `PEFLEET_GOAL_STATE` | A directory for files of this goal outside the repository |
| `PEFLEET_GOAL_TARGET` | The branch the work is meant for, as in `{{target}}`. Empty if there is none |
| `PEFLEET_GOAL_STATUS` | The [status](CONCEPTS.md#goal-status) of the goal. `park` means that a person runs the check with `accept` |
| `PEFLEET_GOAL_TRANSCRIPT` | The transcript of the worker, if there is one |
| `PEFLEET_STEP`, `PEFLEET_STEP_ATTEMPT`, `PEFLEET_STEP_STARTED_AT` | The step, how often it has been started, and when (epoch seconds). For `watch_checks`, the time is that of the errand |
| `PEFLEET_STEP_COMMIT` | The commit at which the goal reached the step. After a gate, that is the one that was approved. Empty for the first step |
| `PEFLEET_STEP_APPROVED_BY` | Who opened the last gate that the goal has passed: `person`, `verdict` for a [verdict from another tool](GATES.md#gate-verdicts-from-other-tools), or `conditions`. Empty before the first one |
| `PEFLEET_ERRAND_KEY` | The key of the errand while `watch_checks` run, otherwise empty |

**The output of a check is an instruction to an agent.** Do not print text that strangers can write, such as comments on a public pull request.

## Watching goals that wait

A goal can wait at a gate for days. Meanwhile its pull requests can get conflicts, or their CI can fail. A gate can name **watchers**, programs that notice such things, and the worker then fixes them while the goal goes on waiting.

```json
{ "name": "await-review", "type": "gate", "watch": ["github/conflicts", "github/ci"], "watch_checks": ["github/pr"] }
```

A watcher is found, run and limited in time like a [check](#checks), and gets the same variables. `PEFLEET_STEP` is the gate. pefleet runs the watchers of a goal every `PEFLEET_WATCH_SECS` while it is stopped at the gate. It also does so when the goal is done, until it is [cleaned up](WORKTREES.md#cleaning-up), with the last gate the goal passed. Two watchers [come with pefleet](#shipped-watchers), and you can write your own.

| Exit code | Meaning | What pefleet does |
|---|---|---|
| `0` | Fine | Nothing |
| `10` | The worker has something to fix | Sends it an **errand**. The first line of the output is the key, the rest is the request |
| `20` | A person has to look | Notifies you once |
| `30` | Cannot tell yet | Looks again at the next interval, however often |
| Other, or `10` without a key or a request | The watcher is broken | Notifies you once |

You are notified again about `20` or a broken watcher only after the watcher has answered `0` or sent an errand, or at another gate.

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

**The output of a watcher is an instruction to an agent**, like that of a check.

While the worker is on an errand:

- The goal stays at its gate, or done. `list` shows the errand.
- The errand is complete under the same conditions as a step: a declaration, everything committed, and the right branch. Then the `watch_checks` run, with one chance to fix each. The worker may push and switch branches if an earlier step was allowed to. The timeout is that of the goal.
- The errand holds the resources of the goal and of the last work step. If they are not free, or `PEFLEET_MAX_ERRANDS` errands are open, the watcher is asked again once there is room. Errands do not count towards `PEFLEET_MAX_PARALLEL`.
- If the errand stalls, times out, fails its checks or needs a person, it ends. You are notified, and `list` keeps the reason. The goal is not parked.
- `approve` is refused, because the result may still change. An approving verdict file waits until the errand has ended, and then takes effect, whether the errand succeeded or not.
- `reject`, `done` and `reset` cancel the errand. pefleet cannot interrupt the worker, so it may still be busy with it for a while. The request for the next step tells it to stop.
- `rm` is refused, and `clean` keeps the goal.

A goal is not watched while its worker is busy or sits at a dialog. If the worker is gone, or its terminal does not answer, `list` says so. pefleet does not start a new one just to watch.

### Shipped watchers

| Watcher | Sends an errand when | Looks again later while |
|---|---|---|
| `github/conflicts` | an open pull request of the goal conflicts with its base. A new commit on either side makes it a new problem | GitHub is still computing whether it can be merged |
| `github/ci` | a check failed on an open pull request. Cancelled runs do not count. A new commit on the pull request makes it a new problem | any check on an open pull request is still running |

Both look at the pull requests in `prs.json`, which the check `github/pr` writes to the state directory of the goal. Merged and closed ones are left alone. All pull requests with the same trouble go into one errand and one key, so if one of them is merged, closed or recovers, the rest counts as a new problem too. Without that file there is nothing to watch. The gates of `full-pr` and `quick-pr` have both watchers. For a gate of your own:

- An earlier step needs the check `github/pr` and `push`, and also `any_branch` if the work is split into several branches.
- Put `github/pr` into `watch_checks`. It makes sure that the fix was pushed, and updates `prs.json`. During an errand it accepts a pull request that you have closed, so that the worker does not open another one. It leaves out pull requests from forks, unless the fork is a git remote of the repository.
- If there is a `segments.json`, put `split/check` before it. It makes sure that the fix is in all branches. Without a `segments.json` it fails.

For a conflict, the worker merges the base into the lowest open branch and that branch into the ones above it. It never rebases. If the stack is too long for one request, you are notified instead. If a conflict needs a decision about behavior, it pushes nothing and you are notified. For a failed check, it finds the cause. It does not fix what fails on the base branch as well, but says so. The request contains the names and links of the failed checks and nothing else from them, because strangers can write into logs and descriptions.

`PEFLEET_GITHUB_CI_IGNORE` is an extended regular expression for the names of checks that do not matter, for example `^(coverage|review)`. It is empty by default, so all matter. If it is not valid, you are notified that the watcher is broken. **Ignore checks that can stay unfinished**, such as a status that waits for an approval. Until they end, `github/ci` reports no failure at all. If several checks have the same name, workflow and event, only the one that started last counts, as in `gh pr checks`.

Both watchers and the checks `github/pr` and `github/screenshots` use the [GitHub CLI](https://cli.github.com/). It has to be logged in (`gh auth login`) for the user and in the environment that the daemon runs in, and to be allowed to read pull requests, checks and commit statuses. The login that `gh auth login` creates in the browser is enough. Others report that fine-grained personal access tokens cannot read checks. We have not tried them. For GitHub Enterprise, log in to its host.

If GitHub cannot be asked, or the answer is not as expected, the watchers look again at the next interval and tell nobody, even if `gh` is logged out. The last answer is in `$PEFLEET_HOME/extension-logs/<goal>.github.conflicts.out` and `<goal>.github.ci.out`.
