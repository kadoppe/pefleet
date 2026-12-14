# <picture><source media="(prefers-color-scheme: dark)" srcset="docs/logo-dark.svg"><source media="(prefers-color-scheme: light)" srcset="docs/logo.svg"><img src="docs/logo.svg" width="36" height="39" alt="Logo: three lanes side by side whose tops sweep up like flames, the middle one orange"></picture> pefleet

pefleet runs several coding agents in parallel from a queue of goals. You write down the work, and pefleet gives each goal its own git worktree and branch, starts an agent for it in a terminal you can watch, checks the result, and moves on to the next goal.

Use it when you have more work than you want to hand out one prompt at a time, and you want agents to stop and wait for you at the points you choose.

- **Work can build on other work.** A goal can wait for another one, or only until that one reaches a certain step, and start from its branch before you have merged it. Goals that name the same resource do not run at the same time.
- **Agents do not grade themselves.** A goal is done when the agent has declared it, the files you named exist, and everything is committed.
- **You decide where to look.** A goal can have steps, with gates between them where it waits for your approval. If you want, a gate [opens by itself](docs/GATES.md#gates-that-open-by-themselves) when conditions of your choice are met.
- **Trouble comes to you.** When a goal times out, stalls or needs an answer, pefleet parks it and sends a notification.
- **The control is plain code.** pefleet never calls an LLM itself. Locks, timeouts and completion checks are deterministic.

pefleet itself never pushes or opens pull requests. It moves a branch of yours only if you choose a pipeline that [lands on the trunk](docs/PIPELINES.md#landing-on-the-trunk), and only after your approval, or that of [conditions that you have put into the pipeline](docs/GATES.md#gates-that-open-by-themselves). It tells the agents not to push either, except in steps that you mark with `push`.

[docs/PATTERN.md](docs/PATTERN.md) explains the design and the reasons behind it.

> **Status:** a personal project, published as a small reference implementation. There is no promise of support. It depends on details of Herdr, Rex, tmux and Claude Code that can change and break it. See [What has been tested](docs/TERMINALS.md#what-has-been-tested).

## Before you run it

**Agents run with whatever permissions you configure.** pefleet adds no sandbox. A worktree keeps goals out of each other's files, but it does not restrict what an agent can do on your machine.

**pefleet never answers a permission dialog.** When an agent asks for an approval, a folder trust confirmation or an answer, pefleet parks the goal and leaves the dialog to you. Work that should run unattended has to be allowed in the agent's own settings beforehand.

## Quick start

This makes a throwaway repository and queues one small goal. The settings file it writes lets Claude Code edit files and commit in that repository without asking. Run all of it inside a Herdr pane, or in any terminal if you use Rex.

```bash
mkdir pefleet-demo && cd pefleet-demo && git init

mkdir .claude
echo '{"permissions": {"allow": ["Edit", "Write", "Bash(git add:*)", "Bash(git commit:*)"]}}' > .claude/settings.json
echo '.pefleet/' > .gitignore
git add -A && git commit -m "Initial commit"

pefleet init
```

If git asks who you are, tell it with `git config --global user.name "Your Name"` and the same with `user.email`, and commit again. The worker needs this too.

If you use Rex or tmux, say so in the settings file:

```bash
echo 'PEFLEET_BACKEND=rex' >> .pefleet/pefleet.conf    # or tmux
```

Add a goal, and see whether anything is missing for it:

```bash
pefleet add hello "Write a short greeting in hello.txt and commit it" --artifact hello.txt
pefleet doctor
```

`doctor` changes nothing. Repair what it lists under "Stops every goal" and "Stops only some goals", and run it again until the last line is `Nothing found that would stop a goal.` It cannot see whether Claude Code is logged in and trusts the new folder. So run `claude` once in this directory, answer what it asks, and leave it again.

Start the daemon. It works in the background and exits when every goal is done and its work is merged.

```bash
pefleet start
```

From anywhere in the repository, see how it is going:

```bash
pefleet list
```

If Claude Code asks something after all, such as whether you trust the folder, the goal is parked. Answer the dialog in the worker's terminal, which is the Herdr workspace or the Rex session `pefleet:hello`, and resume the goal:

```bash
pefleet continue hello
```

When the goal is done, look at the result and merge it:

```bash
git show pefleet/hello
git merge pefleet/hello
```

The next round notices the merge. It removes the worktree, the branch and the goal, and the daemon exits. If you do not want to keep the result, use `pefleet clean hello`. See [Cleaning up](docs/WORKTREES.md#cleaning-up).

For real work, give a goal a [pipeline](docs/PIPELINES.md#shipped-pipelines-and-checks). `quick-trunk` implements it, runs all tests, waits for your approval and puts the result on your branch. `quick-pr` ends in a pull request instead:

```bash
pefleet add greeting "Greet people by their name" --pipeline quick-trunk
```

Its worker needs more permissions than the settings above give, such as running the tests and `git merge`, and writing to `.pefleet/goals`.

In a repository of your own, you need only `pefleet init`, `.pefleet/` in `.gitignore`, and `pefleet doctor` before the first `start`. Commit your `.claude/settings.json` if your permissions are there: a worktree has only what is committed.

The state lives in `.pefleet` at the top of the main checkout. You can run every command from any directory of the repository, also from a subdirectory or another worktree. See [Where the state is](docs/REFERENCE.md#where-the-state-is).

## Changing pefleet

[CONTRIBUTING.md](CONTRIBUTING.md) says how to report a problem, how to build and test pefleet, and what a change needs. [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) says how the program is layered.

## The name

The name is "pe", the end of the account name of the maintainer on GitHub, plus "fleet". It is also a play on Ifrit, the spirit of fire, because pefleet and Ifrit sound alike in Japanese.

## License

[MIT License](LICENSE)
