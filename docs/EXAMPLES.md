# Examples

Seven ways of working that come up often, each with the commands, what you see, and what you have to decide:

- [Small fixes overnight](#small-fixes-overnight)
- [A feature whose design you approve](#a-feature-whose-design-you-approve)
- [A change that other goals wait for](#a-change-that-other-goals-wait-for)
- [Your tests as a check](#your-tests-as-a-check)
- [Goals from your issues](#goals-from-your-issues)
- [A team in which everybody has a queue](#a-team-in-which-everybody-has-a-queue)
- [Reviewing a pull request of somebody else](#reviewing-a-pull-request-of-somebody-else)

**Before you copy one,** [set up your repository](INSTALL.md#in-a-repository-of-your-own), and run `pefleet doctor`. Nobody answers when a worker asks for a permission at night, so [allow what it needs](../README.md#before-you-run-it) beforehand. Run the commands at the top of your main checkout, because some of them write files in `.pefleet` there. If the daemon runs already, leave out `pefleet start`.

**What pefleet prints here is real, but the agents were not.** It comes from a small program that keeps bookmarks, with the [stand-ins of the tests](TERMINALS.md#what-has-been-tested) in place of the terminal, the workers and GitHub. A script wrote the code, the design, the review and the question of the worker. Minutes and hours are seconds here. Only the paths are shortened, and the commands that pefleet suggests are shown without the [sandbox](REFERENCE.md#trying-things-in-a-sandbox) in which they ran.

All but the last one end on your local branch, here `main`, and the last one changes no branch. pefleet pushes nothing. If you work with pull requests, the pipelines that end in `-pr` [do that instead](PIPELINES.md#shipped-pipelines-and-checks).

## Small fixes overnight

**The situation:** you have a list of small things that nobody gets around to. You want to find them done in the morning, and to look at each one before it goes in.

**Before you start,** think of the night. A goal that is parked while it runs all tests, for example with a question, keeps the others from running theirs until you are back. With this setting, they go on. [How long resources are held](CONCEPTS.md#how-long-resources-are-held) says what else it changes. The daemon reads it when it starts, so restart one that runs already:

```bash
echo 'PEFLEET_PARK_HOLDS=0' >> .pefleet/pefleet.conf
```

**In the evening,** add a goal for each fix. `quick-trunk` starts with the code, runs all tests, and then waits for you:

```bash
pefleet add same-twice "Adding an address that is in the list already must not add it a second time" --pipeline quick-trunk
pefleet add empty-list "The command list fails if nothing was ever added. It has to print nothing" --pipeline quick-trunk
pefleet add help-remove "The help does not mention the command remove" --pipeline quick-trunk
pefleet start
```

A little later, `pefleet list` shows that two goals run at the same time, and that the third one waits for a slot:

```text
ID           STATUS   STEP      QUIET  WAITING-ON  NOTE
same-twice   running  1/4 impl  1s     -           -
empty-list   running  1/4 impl  0s     -           -
help-remove  pending  1/4 impl  -      slot        -
```

**In the morning,** `pefleet list` shows two that are ready, and one with a question. The question has not kept the others from going on:

```text
ID           STATUS  STEP              QUIET  WAITING-ON  NOTE
same-twice   park    1/4 impl          -      -           needs a human decision: Should the second add be an error, or do nothing and say so?
empty-list   gate    3/4 await-review  -      -           waiting for review for 3s: review the changes. Approving puts them on main
help-remove  gate    3/4 await-review  -      -           waiting for review for 1s: review the changes. Approving puts them on main
```

Look at the changes of each goal, and at what the worker says about the tests:

```bash
git diff main...pefleet/empty-list
cat .pefleet/goals/empty-list/suite.md
```

**What you decide:**

- **Is it right?** Then `approve`. The worker brings the fix up to date with `main`, and pefleet puts it there.
- **Is something missing?** Then `reject` with a sentence. `--to impl` sends it back to the code.
- **Is there a question?** Answer it with `continue`.

```bash
pefleet approve empty-list
pefleet reject help-remove "Say that remove needs an address too" --to impl
pefleet continue same-twice "Do nothing, say that it is there already, and end with 0"
```

The last two come back to the gate, and you look again. Once you have approved all three, they are on `main`:

```bash
git log --oneline --no-merges main
```

```text
abbeb9b Say what remove needs
6aeee13 Keep each address once
31458bc Name remove in the help
2cb959d Print nothing for an empty list
c37b4e0 Keep bookmarks in a file
```

`pefleet list` is empty then, because pefleet [cleans up](WORKTREES.md#cleaning-up) after a goal whose work is merged. That deletes its worktree and its branch.

## A feature whose design you approve

**The situation:** there are several ways to build something, and you want to agree on one before any code is written.

`full-trunk` begins with a design, but goes on to the code without asking you, unless its worker has a question. So this needs a pipeline of your own. It is `full-trunk` with another gate after the design: `design-review`, which always stops, in place of `decisions`. If the worker has questions, they are in the card of that gate:

```bash
mkdir -p .pefleet/pipelines
cat > .pefleet/pipelines/design-first.json <<'END'
[
  { "name": "requirements", "prompt_file": "requirements.md", "done_when": { "artifacts": ["{{state}}/design.md"] } },
  { "name": "design", "prompt_file": "design.md", "done_when": { "artifacts": ["{{state}}/design.md"] } },
  { "name": "design-review", "type": "gate", "note": "read the design" },
  { "name": "impl", "prompt_file": "impl.md", "timeout_min": 180, "checks": ["review/ran"] },
  { "name": "verify", "prompt_file": "verify.md", "timeout_min": 180 },
  { "name": "suite", "prompt_file": "suite.md", "timeout_min": 180, "resources": ["suite"],
    "done_when": { "artifacts": ["{{state}}/suite.md"] }, "checks": ["suite/ran"] },
  { "name": "await-review", "type": "gate", "note": "review the design and the changes. Approving puts them on {{target}}. The design: {{state}}/design.md" },
  { "name": "land", "prompt_file": "land.md", "timeout_min": 180, "resources": ["suite", "land"], "past_limit": true,
    "repair_to": { "step": "impl", "evidence": "tested" },
    "checks": ["trunk/merged", "suite/ran", "trunk/land"] }
]
END
pefleet add search "Find bookmarks by a part of their address" --pipeline design-first
pefleet start
```

**What you see:** you get a notification, and `pefleet list` says that the goal is at the gate:

```text
ID      STATUS  STEP               QUIET  WAITING-ON  NOTE
search  gate    3/8 design-review  -      -           waiting for review for 1s: read the design
```

The design is a file in `.pefleet`, and the branch has no changes yet:

```bash
cat .pefleet/goals/search/design.md
```

```text
# Search

Wanted: `bookmarks search TEXT` prints the addresses that contain TEXT.

## How to tell that it works
- `bookmarks search exam` prints https://example.com

## Design
- A command `search` that calls `grep -F` on the file.
- Upper and lower case differ, as in the rest of the program.
```

**What you decide:** is this what you meant, and is it the way to build it? A sentence is enough to change it now:

```bash
pefleet reject search "Upper and lower case must not matter"
```

The worker changes the design, and the goal comes back to the gate. Read it again, and let the worker begin with the code:

```bash
pefleet approve search
```

The goal stops once more at `7/8 await-review`, with the code written, tried out and tested. Now you decide whether the result is what you approved. `git diff main...pefleet/search` shows it, and `.pefleet/goals/search/verify.md` says what the worker has tried. If the code has to change, use `reject` with `--to impl`, because without it the goal only goes back to the tests. After a second `pefleet approve search`, it is on `main`.

## A change that other goals wait for

**The situation:** two features need the same new table. The table has to be right first, and then both can be built at the same time.

```bash
pefleet add tags-schema "Add a table for tags to schema.sql, and nothing that uses it yet" --pipeline quick-trunk
pefleet add tags-add "Let the command add take tags for the new address" --after tags-schema --pipeline quick-trunk
pefleet add tags-list "Show the tags of each address in the command list" --after tags-schema --pipeline quick-trunk
pefleet start
```

**What you see:** a little later, `pefleet list` shows that only the first goal runs.

```text
ID           STATUS   STEP      QUIET  WAITING-ON         NOTE
tags-schema  running  1/4 impl  0s     -                  -
tags-add     pending  1/4 impl  -      after:tags-schema  -
tags-list    pending  1/4 impl  -      after:tags-schema  -
```

When `tags-schema` is at its gate, look at `git diff main...pefleet/tags-schema`, and use `pefleet approve tags-schema`. Once the table is on `main`, the other two start from there.

**What you decide:** is the table right? Two goals will build on it, so this is the gate to take your time for. If it is not right, `pefleet reject tags-schema` with a sentence and `--to impl` sends it back, and the other two go on waiting.

And can both wait until you have looked? If not, let one start as soon as the table is at the gate. This was typed while the worker was still writing the table:

```bash
pefleet change tags-list --after tags-schema@await-review
```

```text
tags-list waits for tags-schema@await-review
Waiting for: after:tags-schema@await-review
Its branch will start from the work of tags-schema@await-review
```

Then `tags-list` works while the table still waits for you, and `tags-add` waits for your approval as before:

```text
ID           STATUS   STEP              QUIET  WAITING-ON         NOTE
tags-schema  gate     3/4 await-review  -      -                  waiting for review for 1s: review the changes. Approving puts them on main
tags-add     pending  1/4 impl          -      after:tags-schema  -
tags-list    running  1/4 impl          0s     -                  -
```

This saves time if you approve the table. If you reject it, `tags-list` goes on with the old one. **Then approve `tags-list` only after the new table is on `main`.** We approved it too early, and pefleet parked it:

```text
the check trunk/land needs a person: Look again, then accept (at a gate: approve) or reject. It would also bring commits that are not from this goal and not on main: ed70e3b Add a table for tags.
```

That commit is the table that we had rejected, and `accept` would put it on `main`. So send the goal back, which also lets the new table go on:

```bash
pefleet reject tags-list "The table will not allow the same tag twice for an address. Fit your work to that" --to impl
```

[Starting at a reached step](CONCEPTS.md#starting-at-a-reached-step) has the details.

## Your tests as a check

**The situation:** in `quick-trunk`, the worker runs the tests and writes down that they passed. The check `suite/ran` only looks for that note. You want pefleet to run them itself.

A file of your own with the name of a shipped check [takes its place](TEAM.md#what-wins). So this one is enough for every goal with a pipeline that ends in `-trunk`. Put your own command in place of `make test`:

```bash
mkdir -p .pefleet/extensions/suite
cat > .pefleet/extensions/suite/ran <<'END'
#!/usr/bin/env bash
out=$(make test 2>&1) && exit 0
echo "The tests fail. Repair the cause, and commit:"
tail -30 <<<"$out"
exit 10
END
chmod +x .pefleet/extensions/suite/ran
echo 'PEFLEET_EXTENSION_TIMEOUT_SECS=600' >> .pefleet/pefleet.conf
pefleet extension run suite/ran
```

The line for `pefleet.conf` gives each check, watcher and condition 10 minutes in place of one. Choose a number well above what your tests need: a check that takes longer is stopped and [tried again](EXTENSIONS.md#exit-codes), and the goal is parked only after 10 times. If a test of yours can hang, give it a limit of its own. If a daemon runs already, restart it with `pefleet stop` and `pefleet start`. The last command tries the check on what you have now:

```text
Running .pefleet/extensions/suite/ran in /home/me/app, as a check of a goal made up for this run
  branch main, compared with main at c37b4e0: 0 commits, 0 files not committed
  There is no difference at all, and most checks pass then. To compare with something else: --base REF

It ended with 0 after 0.2s: all is fine.

What pefleet would do: go on.
Nothing in pefleet has changed.
```

Then add a goal as usual:

```bash
pefleet add shout "Print the addresses in upper case" --pipeline quick-trunk
pefleet start
```

**What you see:** here, the worker wrote that all tests had passed, and that was wrong. The check noticed, as `.pefleet/pefleet.log` says:

```text
2026-12-14 12:11:37 CHECK shout: suite/ran asks for a fix: The tests fail. Repair the cause, and commit:
2026-12-14 12:11:39 GATE shout: waiting for a person at 3/4 await-review
```

The worker got the output of the tests, and its next try passed. If the tests fail a second time, the goal is parked, and `pefleet list` shows why. Then help the worker with `pefleet continue` and a hint, or repair it yourself and use `pefleet accept`. Until you do, no other goal can run all its tests, unless you use `PEFLEET_PARK_HOLDS=0` as in [the first example](#small-fixes-overnight).

**What you decide:**

- **How did the tests pass?** The worker can also change the tests. Here it did, so look at that part of the difference first:

  ```bash
  git diff main...pefleet/shout -- tests
  ```

  ```text
  diff --git a/tests/test-add b/tests/test-add
  index 37d2b0c..4081ccc 100644
  --- a/tests/test-add
  +++ b/tests/test-add
  @@ -1,3 +1,3 @@
   export BOOKMARKS=$(mktemp)
   ../bookmarks add https://example.com
  -[ "$(../bookmarks list)" = https://example.com ]
  +[ "$(../bookmarks list)" = HTTPS://EXAMPLE.COM ]
  ```

  That is right for this goal. In another one, it could hide a mistake. The same goes for the files that your command uses, such as the `Makefile`.
- **Are your tests fast enough for this?** The check runs them after the worker has, and again before the work lands. [Everything else in the queue waits](EXTENSIONS.md#while-a-check-runs) meanwhile. If they take long, let the check run only the most important ones.

## Goals from your issues

**The situation:** your team writes down work as issues on GitHub, and you mark those that are ready with a label. You want goals from them, and no goal from a text that somebody else changed after you had looked.

**Once,** say where the issues are, and whose issues count: yours and those of your colleagues. [Goals from issues](ISSUES.md#switching-it-on) says how to find the IDs, and what else you can set. A project cannot set these, so [in a team](#a-team-in-which-everybody-has-a-queue) everybody does it in their own `pefleet.conf`:

```bash
cat >> .pefleet/pefleet.conf <<'END'
PEFLEET_TRACKER=tracker/github
PEFLEET_TRACKER_PEOPLE="github:1001 github:1002"
PEFLEET_GITHUB_ISSUES=team/bookmarks
END
pefleet issues
```

**What you see:** the issues with the label `accepted`. You are ada, and bob is the colleague. The first issue is from bob, and the other two are from eve, whom you do not know. You have set the label on all three. eve has changed the last one since then, so it does not count:

```text
https://github.com/team/bookmarks/issues/12  accepted by ada  Import addresses from a file
https://github.com/team/bookmarks/issues/14  accepted by ada  Sort the list by the time of adding
https://github.com/team/bookmarks/issues/15  not accepted     eve (github:1003) has changed the text after it was accepted, or less than 10 minutes before. Read it and accept it again
```

pefleet copies nothing from the issue into a goal. You, or an agent that you talk to, write the prompt from it. The issue 14 is only one sentence, so its prompt also says what the worker would otherwise have to guess: when the work is done. `--from` notes where a goal comes from:

```bash
mkdir -p .pefleet/briefs
cat > .pefleet/briefs/import.md <<'END'
Add a command `bookmarks import FILE`. It adds each line of FILE that is not in the list yet, in the order of the file.
Done when: a test imports a file with one new and one known address, and the list has each address once.
Not part of it: the files that browsers export, such as HTML.
END
cat > .pefleet/briefs/sort.md <<'END'
The command list shows the newest addresses first.
Done when: a test adds two addresses, and list prints the second one first.
Not part of it: an option for the old order.
END
pefleet add import --prompt-file .pefleet/briefs/import.md --pipeline quick-trunk --from https://github.com/team/bookmarks/issues/12
pefleet add sort --prompt-file .pefleet/briefs/sort.md --pipeline quick-trunk --from https://github.com/team/bookmarks/issues/14
```

For the second goal, pefleet says what the issue lacks. It does not read your prompt for that:

```text
Added import, from https://github.com/team/bookmarks/issues/12
Added sort, from https://github.com/team/bookmarks/issues/14
The issue lacks something that a worker needs (issue/form):
  Done when: how somebody can check that the work is done
  Out of scope: what is near, and not part of it
  Already decided: what is settled, and why
If the prompt does not say it either, give the goal a better one before it starts: pefleet change sort --prompt-file FILE
```

`pefleet list` names the issue of each goal:

```text
ID      STATUS   STEP      QUIET  WAITING-ON  NOTE
import  pending  1/4 impl  -      (ready)     from https://github.com/team/bookmarks/issues/12
sort    pending  1/4 impl  -      (ready)     from https://github.com/team/bookmarks/issues/14
No daemon is running, so nothing goes on here. Start it with: pefleet start
```

Then `pefleet start`, and from there on they go [as all others](#small-fixes-overnight).

**What you decide:**

- **Does the prompt say what the issue lacks?** pefleet looks at the issue only when you add the goal, and never compares it with your prompt. What the prompt leaves out, the worker does not know: its request names the issue, but says that the request counts and not the page. `pefleet change`, as the hint says, works only until the goal starts, and with a daemon that runs, that can be at once. So write the whole prompt before `add`.
- **Is the changed issue still right?** Read what eve has changed. If you agree, remove the label, and set it again, at least 10 minutes after the last change. Until then, `add --from` refuses it:

  ```text
  pefleet: no goal can be made from https://github.com/team/bookmarks/issues/15: eve (github:1003) has changed the text after it was accepted, or less than 10 minutes before. Read it and accept it again
  ```

- **When is the issue over?** pefleet does not close it, so do that yourself once the work is on `main`. As long as it is open, `pefleet issues` lists it as taken:

  ```text
  https://github.com/team/bookmarks/issues/12  taken by import (pending)  Import addresses from a file
  https://github.com/team/bookmarks/issues/14  taken by sort (pending)    Sort the list by the time of adding
  https://github.com/team/bookmarks/issues/15  not accepted               eve (github:1003) has changed the text after it was accepted, or less than 10 minutes before. Read it and accept it again
  ```

  A second goal from an issue is refused, also after the first one has left the queue. Use `--again` if the first one was given up.

## A team in which everybody has a queue

**The situation:** you and bob work on the same repository, each with pefleet on your own machine. The workers of both of you should follow the same rules and pass the same tests, and both of you take goals from the same issues.

**One of you** puts what everybody needs into `.pefleet-project`: here the rules for all steps, [the check from above](#your-tests-as-a-check) that runs the tests, and the time it needs. Commit it, and push it or merge it as every other change:

```bash
mkdir -p .pefleet-project/rules .pefleet-project/extensions/suite
cat > .pefleet-project/rules/all.md <<'END'
- Keep the program one bash script, and add no dependencies.
- Every command needs a test in tests/.
END
cat > .pefleet-project/settings.conf <<'END'
PEFLEET_EXTENSION_TIMEOUT_SECS=600
END
cat > .pefleet-project/extensions/suite/ran <<'END'
#!/usr/bin/env bash
out=$(make test 2>&1) && exit 0
echo "The tests fail. Repair the cause, and commit:"
tail -30 <<<"$out"
exit 10
END
chmod +x .pefleet-project/extensions/suite/ran
git add .pefleet-project
git commit -m "Share the rules and the tests for pefleet"
```

**What you see:** from then on, pefleet uses none of it before you have looked at it. Until then, `add`, `start` and the other commands that start work stop, on both of your machines. Only while a daemon runs, they warn and go on, and the daemon goes on with what it had when it started:

```text
pefleet: this project has settings, rules or programs for pefleet that you have not allowed. Look at them with: pefleet allow
To work without them: PEFLEET_PROJECT=0 in /home/me/app/.pefleet/pefleet.conf
```

**Each of you** stops the daemon, so that no goal starts without the files, pulls, looks at the files, and allows them. Without a daemon, `pefleet stop` only says so:

```bash
pefleet stop
git pull
pefleet allow
```

```text
=== new: extensions/suite/ran (executable)
+#!/usr/bin/env bash
+out=$(make test 2>&1) && exit 0
+echo "The tests fail. Repair the cause, and commit:"
+tail -30 <<<"$out"
+exit 10

=== new: rules/all.md
+- Keep the program one bash script, and add no dependencies.
+- Every command needs a test in tests/.

=== new: settings.conf
+PEFLEET_EXTENSION_TIMEOUT_SECS=600

.pefleet-project of HEAD at fd58d52, "Share the rules and the tests for pefleet"
Settings:
  PEFLEET_EXTENSION_TIMEOUT_SECS  600
Instructions for the agents:
  new      rules/all.md, 2 lines
Runs on this machine, with your permissions:
  new      extensions/suite/ran (executable), 5 lines, instead of pefleet's
Allow this version (3ed87bde268499caf79950a5a9d490358fdd29e8)? [y/N] y
Allowed .pefleet-project of HEAD at fd58d52 (version 3ed87bde268499caf79950a5a9d490358fdd29e8)
```

Then goals get the rules and the check:

```bash
pefleet add help "The help does not mention the command list" --pipeline quick-trunk
pefleet start
```

When somebody changes the files later, pefleet goes on with the version that you have allowed, and says so, here before the output of `pefleet list`:

```text
pefleet: .pefleet-project has changed on HEAD. Still using the version of 2026-12-17. See what is new: pefleet allow
ID    STATUS   STEP      QUIET  WAITING-ON  NOTE
help  pending  1/4 impl  -      (ready)     -
No daemon is running, so nothing goes on here. Start it with: pefleet start
```

Then `pefleet allow` shows only what is new:

```text
=== changed: rules/all.md
 - Keep the program one bash script, and add no dependencies.
 - Every command needs a test in tests/.
+- Write the help of each command in its own function.

.pefleet-project of HEAD at b72ac3d, "Ask for help texts in functions"
Instructions for the agents:
  changed  rules/all.md, 3 lines
Allow this version (06d6f6a4c9e6817d850be49d0c10f7c5478295d6)? [y/N] y
Allowed .pefleet-project of HEAD at b72ac3d (version 06d6f6a4c9e6817d850be49d0c10f7c5478295d6)
```

**What you decide:**

- **Do you allow it?** The check is a program that runs on your machine with your permissions, and the rules are instructions to your workers. So read it as you read code that you run, also when a colleague whom you trust has written it. Nothing of it counts before you agree, also not after a pull.
- **Who takes which issue?** The note that an issue is taken is in your queue only. After you have made the goal `import` from issue 12, bob's `pefleet issues` still offers it to him:

  ```text
  https://github.com/team/bookmarks/issues/12  accepted by ada  Import addresses from a file
  https://github.com/team/bookmarks/issues/14  accepted by ada  Sort the list by the time of adding
  https://github.com/team/bookmarks/issues/15  not accepted     eve (github:1003) has changed the text after it was accepted, or less than 10 minutes before. Read it and accept it again
  ```

  So agree on it, for example by assigning an issue to yourself on GitHub before you make a goal from it. pefleet does not look at that.
- **What is only yours?** Settings for your machine, such as the tracker, the terminal or `PEFLEET_PARK_HOLDS`, stay in your `pefleet.conf`. A file of your own with the name of one in the project [takes its place](TEAM.md#what-wins) on your machine, and `pefleet check` lists those. What has to hold for everybody belongs into CI as well.

[Sharing pefleet with a team](TEAM.md) has the rest: what a project can set, and what `allow` does not cover.

## Reviewing a pull request of somebody else

**The situation:** a colleague asks you for a review. You want an agent to read the change first, and then choose yourself what you say on GitHub.

**This is for pull requests of people who are not out to harm you.** The agent reads their text, and it can do with your login whatever you can. Nothing on this page keeps it from pushing or writing on GitHub: the request only asks it not to.

You need the [GitHub CLI](https://cli.github.com/), logged in, jq, and a remote for the repository that the pull request goes to. No shipped pipeline does this. The files are in [examples/review-pr](../examples/review-pr), which is not part of the installation, so copy them from a clone of pefleet:

```bash
mkdir -p .pefleet
cp -R path/to/pefleet/examples/review-pr/. .pefleet/
```

| File | What it is for |
|---|---|
| [`pipelines/review-pr.json`](../examples/review-pr/pipelines/review-pr.json) | A step for the agent, and a gate for you |
| [`prompts/review-pr.md`](../examples/review-pr/prompts/review-pr.md) | The request. Change it if you want to have other things looked at |
| [`extensions/theirs/get`](../examples/review-pr/extensions/theirs/get) | The agent calls this to get the pull request, also from a fork |
| [`extensions/theirs/unchanged`](../examples/review-pr/extensions/theirs/unchanged) | Check: the goal has committed nothing |
| [`extensions/theirs/comments`](../examples/review-pr/extensions/theirs/comments) | Check: the comments have the form that GitHub takes, and are about lines in the diff |
| [`extensions/theirs/send`](../examples/review-pr/extensions/theirs/send) | You call this at the gate |

The agent reviews the diff itself. Where relevant it looks for problems with concurrent edits, interruption and dependencies that are unavailable or do not answer in time. This needs no delegation or execution of the proposed code. If you copied the example earlier, update item 4 of `prompts/review-pr.md` to include these questions.

The agent has to be allowed to run `get`, `git diff`, `git show`, `git grep` and `git rev-parse`, and to write into `.pefleet/goals`. Then add a goal for each review. The address has to end with the number:

```bash
pefleet add pr-123 "Review https://github.com/OWNER/REPOSITORY/pull/123" --pipeline review-pr --review-of https://github.com/OWNER/REPOSITORY/pull/123
pefleet start
```

**What you see:** the goal starts [where every goal does](WORKTREES.md#starting-point), by default from what your main checkout has, and the pull request is only in git. So its `CLAUDE.md`, its settings for agents and its hooks are not used, **unless you have checked it out there yourself**. When the review is ready, `pefleet list` says where it is:

```text
ID      STATUS  STEP      QUIET  WAITING-ON  NOTE
pr-123  gate    2/2 pick  -      -           waiting for review for 2s: read /home/me/app/.pefleet/goals/pr-123/review.md and comments.json, and send what you want of it. Approving only ends the goal. Once the author has answered you, reject the goal so that the worker looks at its review again in the light of the answer
```

- **`review.md` is for you.** It also says what the agent is not sure about.
- **`comments.json` is for the author:** a summary, which says whether the change should go in and what has to change before, and the comments for single lines. Each of them begins with `Must change:`, `Should change:` or `Suggestion:`. For other words or another language, change the request and the line `words=` in `comments`.

**What you decide:**

- **What do you want to say?** Read the summary too, because no program can tell whether a doubt from `review.md` has got into it. Then send all of it as a pending review, which only you can see. In the browser, delete what you do not want, and submit the rest:

  ```bash
  .pefleet/extensions/theirs/send pr-123
  ```

  The script never submits a review, so it cannot approve anything either. It checks the file once more, and takes only the keys that such a review needs. If GitHub refuses it all the same, use `reject` with what it says.
- **Are there new commits?** Nobody tells you before you send. But then the script says so, and sends nothing. Let the agent look again, or use `--anyway` if the review is still right:

  ```bash
  pefleet reject pr-123 "There are new commits. Look at what is new"
  ```

  If you have sent a review already, submit or delete it first. If you have submitted it, also say in the sentence that the comments were posted.
- **Do you have a pending review there already,** for example one that you began in the browser? Then the script says so and sends nothing. Submit or delete it yourself. GitHub is said to allow only one for each person and pull request. Its [documentation](https://docs.github.com/en/rest/pulls/reviews) does not say that, nor whether its list of reviews shows yours while it is pending. If the list does not, the script cannot warn you. It then sends the review, and if GitHub refuses it, shows the answer.
- **Have you asked the author something on GitHub?** With [`PEFLEET_FOLLOW=follow/github`](OPERATING.md#who-has-the-next-move), the goal then waits for the author: `list` says `others`, and `inbox` hides it. When the author answers, with a comment, a review, a reply in a thread or a new commit of theirs, it comes back to you, and NEXT MOVE says that the author has answered. An answer can change what the review rests on, so let the agent look again. It reads what has been said on the pull request:

  ```bash
  pefleet reject pr-123 "The author has answered. Look again in the light of the answer"
  ```

  For this, the agent writes the address of the pull request into `reviewing.json` in the state of the goal. Older copies of the example do not, so copy `get`, `review-pr.md` and `review-pr.json` again. A goal that is at its gate already gets the file only when its agent runs `get` again, after a `reject`, unless you write it yourself. Without a follower, the goal waits for you all the time.
- **Is the review over?** Then `pefleet approve pr-123`, whether you have posted anything or not. On a card asking just that question, a [written yes](OPERATING.md#yes-and-no-at-a-gate) lets the operator finish the review once. Neither route approves or merges anything on GitHub. Both files stay, so another review later needs another ID, such as `pr-123-2`. Send before you approve, because the script needs the worktree.

**What is checked:** that the branch of the goal has no new commits, that git sees no changed files in its worktree, and the form of `comments.json`. pefleet does not notice anything else that the agent does. Your [rules for all steps](PIPELINES.md#prompt-files-and-rules) also reach this goal, so see that none of them asks for a commit or a push.

**What has been tried for real:** an earlier form of this example, once, with a real agent and a pull request of about 750 changed lines on GitHub. Five comments, also for old lines and for several lines at once, arrived as a pending review, and nothing was public. That form had no summary and no fixed words, and the review was sent with a command. The check `comments`, the script `send` and what they do about new commits or a pending review have only met [stand-ins](TERMINALS.md#what-has-been-tested). So when you submit, see whether the summary is there. If it is not, copy it from `body` in `comments.json`.
