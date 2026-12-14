# Examples

Four ways of working that come up often, each with the commands, what you see, and what you have to decide:

- [Small fixes overnight](#small-fixes-overnight)
- [A feature whose design you approve](#a-feature-whose-design-you-approve)
- [A change that other goals wait for](#a-change-that-other-goals-wait-for)
- [Your tests as a check](#your-tests-as-a-check)

If several people work on the repository, each with a queue of their own, read [Sharing pefleet with a team](TEAM.md).

**Before you copy one,** [set up your repository](INSTALL.md#in-a-repository-of-your-own), and run `pefleet doctor`. Nobody answers when a worker asks for a permission at night, so [allow what it needs](../README.md#before-you-run-it) beforehand. If the daemon runs already, leave out `pefleet start`.

**The output is real, but the agents were not.** It comes from a small program that keeps bookmarks, with the [stand-ins of the tests](TERMINALS.md#what-has-been-tested) in place of the terminal and the workers. So minutes and hours are seconds here. Only the paths are shortened.

All four end on your local branch, here `main`, and nothing is pushed. If you work with pull requests, the pipelines that end in `-pr` [do that instead](PIPELINES.md#shipped-pipelines-and-checks).

## Small fixes overnight

**The situation:** you have a list of small things that nobody gets around to. You want to find them done in the morning, and to look at each one before it goes in.

**In the evening,** add a goal for each fix. `quick-trunk` starts with the code, runs all tests, and then waits for you:

```bash
pefleet add same-twice "Adding an address that is in the list already must not add it a second time" --pipeline quick-trunk
pefleet add empty-list "The command list fails if nothing was ever added. It has to print nothing" --pipeline quick-trunk
pefleet add help-remove "The help does not mention the command remove" --pipeline quick-trunk
pefleet start
pefleet list
```

Two goals run at the same time, and the third one waits for a slot:

```text
ID           STATUS   STEP      QUIET  WAITING-ON  NOTE
same-twice   running  1/4 impl  1s     -           -
empty-list   running  1/4 impl  0s     -           -
help-remove  pending  1/4 impl  -      slot        -
```

Your computer has to stay awake. And if a worker has a question while it runs all tests, its goal keeps the others from running theirs until you answer. With `PEFLEET_PARK_HOLDS=0` in `.pefleet/pefleet.conf`, they go on. [How long resources are held](CONCEPTS.md#how-long-resources-are-held) says what else that changes.

**In the morning,** `pefleet list` shows two that are ready, and one with a question. The question has not kept the others from going on:

```text
ID           STATUS  STEP              QUIET  WAITING-ON  NOTE
same-twice   park    1/4 impl          -      -           needs a human decision: Should the second add be an error, or do nothing and say so?
empty-list   gate    3/4 await-review  -      -           waiting for review for 3s: review the changes. Approving puts them on the trunk
help-remove  gate    3/4 await-review  -      -           waiting for review for 1s: review the changes. Approving puts them on the trunk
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

`full-trunk` begins with a design, but goes on to the code without asking you. So this needs a pipeline of your own. It is `full-trunk` with one more line, the gate `design-review`:

```bash
mkdir -p .pefleet/pipelines
cat > .pefleet/pipelines/design-first.json <<'END'
[
  { "name": "requirements", "prompt_file": "requirements.md", "done_when": { "artifacts": ["{{state}}/design.md"] } },
  { "name": "design", "prompt_file": "design.md" },
  { "name": "design-review", "type": "gate", "note": "read the design" },
  { "name": "impl", "prompt_file": "impl.md", "timeout_min": 180, "checks": ["review/ran"] },
  { "name": "verify", "prompt_file": "verify.md", "timeout_min": 180 },
  { "name": "suite", "prompt_file": "suite.md", "timeout_min": 180, "resources": ["suite"],
    "done_when": { "artifacts": ["{{state}}/suite.md"] }, "checks": ["suite/ran"] },
  { "name": "await-review", "type": "gate", "note": "review the design and the changes. Approving puts them on the trunk" },
  { "name": "land", "prompt_file": "land.md", "timeout_min": 180, "resources": ["suite", "land"], "past_limit": true,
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

The goal stops once more at `7/8 await-review`, with the code written, tried out and tested. Now you decide whether the result is what you approved. `git diff main...pefleet/search` shows it, and `.pefleet/goals/search/verify.md` says what the worker has tried. After a second `pefleet approve search`, it is on `main`.

## A change that other goals wait for

**The situation:** two features need the same new table. The table has to be right first, and then both can be built at the same time.

```bash
pefleet add tags-schema "Add a table for tags to schema.sql, and nothing that uses it yet" --pipeline quick-trunk
pefleet add tags-add "Let the command add take tags for the new address" --after tags-schema --pipeline quick-trunk
pefleet add tags-list "Show the tags of each address in the command list" --after tags-schema --pipeline quick-trunk
pefleet start
pefleet list
```

**What you see:** only the first goal runs.

```text
ID           STATUS   STEP      QUIET  WAITING-ON         NOTE
tags-schema  running  1/4 impl  0s     -                  -
tags-add     pending  1/4 impl  -      after:tags-schema  -
tags-list    pending  1/4 impl  -      after:tags-schema  -
```

When `tags-schema` is at its gate, look at `git diff main...pefleet/tags-schema`, and use `pefleet approve tags-schema`. Once the table is on `main`, the other two start from there.

**What you decide:** is the table right? Two goals will build on it, so this is the gate to take your time for. And can both wait until you have looked? If not, let one start as soon as the table is at the gate:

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
tags-schema  gate     3/4 await-review  -      -                  waiting for review for 1s: review the changes. Approving puts them on the trunk
tags-add     pending  1/4 impl          -      after:tags-schema  -
tags-list    running  1/4 impl          0s     -                  -
```

This saves time if you approve the table. If you reject it, `tags-list` goes on with the old one. When we approved `tags-list` before the new table was there, pefleet did not let it land, and asked:

```text
the check trunk/land needs a person: Look again, then accept (at a gate: approve) or reject. It would also bring commits that are not from this goal and not on main: ed70e3b Add a table for tags.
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

The line for `pefleet.conf` gives checks 10 minutes, because a check is stopped after one minute otherwise. If a daemon runs already, restart it with `pefleet stop` and `pefleet start`. The last command tries the check on what you have now:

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

The worker got the output of the tests, and its next try passed. If the tests fail a second time, the goal is parked, and `pefleet list` shows why.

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

  That is right for this goal. In another one, it could hide a mistake.
- **Are your tests fast enough for this?** The check runs them after the worker has, and again before the work lands. [Everything else in the queue waits](EXTENSIONS.md#while-a-check-runs) meanwhile. If they take long, let the check run only the most important ones.
