# <picture><source media="(prefers-color-scheme: dark)" srcset="docs/logo-dark.svg"><source media="(prefers-color-scheme: light)" srcset="docs/logo.svg"><img src="docs/logo.svg" width="36" height="39" alt="Logo: three lanes side by side whose tops sweep up like flames, the middle one orange"></picture> pefleet

pefleet runs several coding agents in parallel from a queue of goals. You write down the work, or tell one session of Claude Code what you want, and pefleet gives each goal its own git worktree and branch, starts an agent for it in a terminal you can watch, checks the result, and moves on to the next goal.

<!-- #39: the recording goes here, less than a minute, with a text that says what it shows. Until then, nothing is here. -->

- **You talk to one session, however many goals run.** With the [plugin for Claude Code](docs/OPERATING.md#skills-for-claude-code), you ask for work and answer there. Only dialogs, such as a login or a permission, are answered in the worker's terminal.
- **Each goal takes the way that fits it.** A [pipeline that comes with pefleet](docs/PIPELINES.md#shipped-pipelines-and-checks) begins with a design or goes straight to the code. You can [compose your own](docs/PIPELINES.md#steps-and-gates) in JSON, say for an investigation that ends with a report. Checks can be in any language, and terminals, limits and notifications are [settings](docs/REFERENCE.md#settings).
- **You can queue a whole plan.** A goal can [wait for another one](docs/CONCEPTS.md#dependencies-and-resources), or only until that one reaches a certain step, and start from its branch before that is merged. Goals that need the same resource take turns.
- **You decide where to look.** Put a gate after any step. Other goals can go on while one waits there, and you [approve it or send it back](docs/GATES.md#approving-and-rejecting) with a sentence to the same worker.
- **What you approved is what lands.** If the worker changes more than conflicts after your approval, the shipped pipelines that [land on the trunk](docs/PIPELINES.md#landing-on-the-trunk) ask you again and show that part.
- **No LLM runs the process.** Programs decide what starts next and when a step is complete, by the same rules each time. That uses no tokens. Only the agents do.

Agents do not grade themselves: a step is complete when the agent has declared it, the files you named exist, everything is committed, and your [checks](docs/EXTENSIONS.md#checks) pass. When a goal times out, stalls or needs an answer, it waits for you, and [you get a notification](docs/OPERATING.md#when-a-goal-waits-for-a-person).

pefleet itself never pushes or opens pull requests. It tells the agents not to push either, except in steps that you mark with `push`. pefleet moves a branch of yours only if you choose a pipeline that [lands on the trunk](docs/PIPELINES.md#landing-on-the-trunk), and only after your approval, or that of [conditions that you have put into the pipeline](docs/GATES.md#gates-that-open-by-themselves).

> **Status:** a personal project, published as a small reference implementation. There is no promise of support. It depends on details of Herdr, Rex, tmux and Claude Code that can change and break it. See [What has been tested](docs/TERMINALS.md#what-has-been-tested).

## Who it is for

Use it when you have more work than you want to hand out one prompt at a time, and you want agents to stop and wait for you at the points you choose. It is too much for one small change, or for work that needs you all the time.

<!-- #40: when to use pefleet and when not takes the place of this section, or of its last sentence with a link to a page. Its heading can change, since nothing links to it. -->

## Before you run it

**Agents run with whatever permissions you configure.** pefleet adds no sandbox. A worktree keeps goals out of each other's files, but it does not restrict what an agent can do on your machine.

**pefleet never answers a permission dialog.** When an agent asks for an approval, a folder trust confirmation or an answer, pefleet parks the goal and leaves the dialog to you. Work that should run unattended has to be allowed in the agent's own settings beforehand.

## Install

You need macOS, git, [Claude Code](https://claude.com/claude-code), and one of the terminals [Herdr](https://herdr.dev), [Rex](https://www.superlogical.com/rex) and [tmux](https://github.com/tmux/tmux). The pipelines that come with pefleet also need jq, and those that end in a pull request the [GitHub CLI](https://cli.github.com/). On Linux the tests pass, but pefleet has not been used there for real. [Requirements](docs/INSTALL.md#requirements) has the versions.

With Homebrew, on Apple silicon and Linux:

```bash
brew install kadoppe/tap/pefleet
```

You can also [install a package on Ubuntu and Debian, download an archive or build pefleet from source](docs/INSTALL.md#install). On an Intel Mac, only building from source is left. After an update, [restart the daemon](docs/INSTALL.md#updating).

## Quick start

This makes a throwaway repository and queues one small goal. The settings file it writes lets Claude Code edit files and commit in that repository without asking. Run all of it inside a Herdr pane, or in any terminal if you use Rex or tmux.

```bash
mkdir pefleet-demo && cd pefleet-demo && git init

mkdir .claude
echo '{"permissions": {"allow": ["Edit", "Write", "Bash(git add:*)", "Bash(git commit:*)"]}}' > .claude/settings.json
echo '.pefleet/' > .gitignore
git add -A && git commit -m "Initial commit"

pefleet init
echo 'PEFLEET_BACKEND=herdr' >> .pefleet/pefleet.conf    # or rex, or tmux
```

Run `claude` once in this directory, answer what it asks, and leave it again. Then add a goal, and see whether anything is missing for it:

```bash
pefleet add hello "Write a short greeting in hello.txt and commit it" --artifact hello.txt
pefleet doctor
```

Repair what `doctor` lists, until its last line is `Nothing found that would stop a goal.` Start the daemon, which works in the background, and see how it is going:

```bash
pefleet start
pefleet list
```

When the goal is done, look at the result and remove the worktree:

```bash
git show pefleet/hello
pefleet clean
```

If git asks who you are, or the goal is parked, see [If the quick start stops](docs/INSTALL.md#if-the-quick-start-stops). For real work, go on with [In a repository of your own](docs/INSTALL.md#in-a-repository-of-your-own): there, a goal gets a pipeline, and waits for your approval before anything lands.

## Skills for Claude Code

An agent can add goals for you, look after the queue, and ask you for decisions. Two skills tell it how:

```bash
claude plugin install pefleet --marketplace https://github.com/kadoppe/pefleet.git
```

Restart Claude Code, and say what you want done, or "Take over the queue". [Talking to an agent about the queue](docs/OPERATING.md#talking-to-an-agent-about-the-queue) has more.

## Documentation

`pefleet help` lists the commands. These pages have the rest:

| Page | What is in it |
|---|---|
| [Installing](docs/INSTALL.md) | <a name="requirements" href="docs/INSTALL.md#requirements">Requirements</a>, <a name="updating" href="docs/INSTALL.md#updating">Updating</a> |
| [How it works](docs/CONCEPTS.md) | <a name="how-it-works" href="docs/CONCEPTS.md#how-it-works">How it works</a>, <a name="when-a-goal-is-complete" href="docs/CONCEPTS.md#when-a-goal-is-complete">When a goal is complete</a>, <a name="goal-status" href="docs/CONCEPTS.md#goal-status">Goal status</a>, <a name="dependencies-and-resources" href="docs/CONCEPTS.md#dependencies-and-resources">Dependencies and resources</a>, <a name="starting-at-a-reached-step" href="docs/CONCEPTS.md#starting-at-a-reached-step">Starting at a reached step</a>, <a name="who-goes-first" href="docs/CONCEPTS.md#who-goes-first">Who goes first</a>, <a name="several-places" href="docs/CONCEPTS.md#several-places">Several places</a>, <a name="putting-a-goal-first" href="docs/CONCEPTS.md#putting-a-goal-first">Putting a goal first</a>, <a name="how-long-resources-are-held" href="docs/CONCEPTS.md#how-long-resources-are-held">How long resources are held</a> |
| [Pipelines](docs/PIPELINES.md) | <a name="steps-and-gates" href="docs/PIPELINES.md#steps-and-gates">Steps and gates</a>, <a name="prompt-files-and-rules" href="docs/PIPELINES.md#prompt-files-and-rules">Prompt files and rules</a>, <a name="shipped-pipelines-and-checks" href="docs/PIPELINES.md#shipped-pipelines-and-checks">Shipped pipelines and checks</a>, <a name="landing-on-the-trunk" href="docs/PIPELINES.md#landing-on-the-trunk">Landing on the trunk</a> |
| [Gates](docs/GATES.md) | <a name="approving-and-rejecting" href="docs/GATES.md#approving-and-rejecting">Approving and rejecting</a>, <a name="gates-that-open-by-themselves" href="docs/GATES.md#gates-that-open-by-themselves">Gates that open by themselves</a>, <a name="shipped-conditions"></a><a name="conditions-of-your-own"></a><a name="when-they-are-asked"></a><a name="switching-it-off"></a><a name="what-has-opened"></a><a name="gate-verdicts-from-other-tools" href="docs/GATES.md#gate-verdicts-from-other-tools">Gate verdicts from other tools</a> |
| [Checks and watchers](docs/EXTENSIONS.md) | <a name="checks" href="docs/EXTENSIONS.md#checks">Checks</a>, <a name="watching-goals-that-wait" href="docs/EXTENSIONS.md#watching-goals-that-wait">Watching goals that wait</a>, <a name="shipped-watchers" href="docs/EXTENSIONS.md#shipped-watchers">Shipped watchers</a> |
| [Running a queue](docs/OPERATING.md) | <a name="talking-to-an-agent-about-the-queue" href="docs/OPERATING.md#talking-to-an-agent-about-the-queue">Talking to an agent about the queue</a>, <a name="the-daemon" href="docs/OPERATING.md#the-daemon">The daemon</a>, <a name="when-a-goal-waits-for-a-person" href="docs/OPERATING.md#when-a-goal-waits-for-a-person">When a goal waits for a person</a>, <a name="letting-an-agent-look-after-the-queue" href="docs/OPERATING.md#letting-an-agent-look-after-the-queue">Letting an agent look after the queue</a> |
| [When something is in the way](docs/TROUBLESHOOTING.md) | <a name="dealing-with-a-parked-goal" href="docs/TROUBLESHOOTING.md#dealing-with-a-parked-goal">Dealing with a parked goal</a>, <a name="stall-detection" href="docs/TROUBLESHOOTING.md#stall-detection">Stall detection</a>, <a name="known-limits" href="docs/TROUBLESHOOTING.md#known-limits">Known limits</a> |
| [Times, tokens and reports](docs/REPORTS.md) | <a name="where-the-time-goes" href="docs/REPORTS.md#where-the-time-goes">Where the time goes</a>, <a name="the-queue-on-the-whole-screen" href="docs/REPORTS.md#the-queue-on-the-whole-screen">The queue on the whole screen</a>, <a name="the-whole-queue-for-other-programs" href="docs/REPORTS.md#the-whole-queue-for-other-programs">The whole queue for other programs</a>, <a name="tokens" href="docs/REPORTS.md#tokens">Tokens</a> |
| [Worktrees](docs/WORKTREES.md) | <a name="worktrees" href="docs/WORKTREES.md#worktrees">Worktrees</a>, <a name="starting-point" href="docs/WORKTREES.md#starting-point">Starting point</a>, <a name="cleaning-up" href="docs/WORKTREES.md#cleaning-up">Cleaning up</a>, <a name="copying-untracked-files" href="docs/WORKTREES.md#copying-untracked-files">Copying untracked files</a>, <a name="running-a-setup-command" href="docs/WORKTREES.md#running-a-setup-command">Running a setup command</a>, <a name="taking-over-existing-work" href="docs/WORKTREES.md#taking-over-existing-work">Taking over existing work</a> |
| [Teams](docs/TEAM.md) | <a name="sharing-with-a-team" href="docs/TEAM.md#sharing-with-a-team">Sharing with a team</a>, <a name="what-wins" href="docs/TEAM.md#what-wins">What wins</a>, <a name="settings-of-a-project" href="docs/TEAM.md#settings-of-a-project">Settings of a project</a>, <a name="what-allow-does-not-cover"></a><a name="moving-over" href="docs/TEAM.md#moving-over">Moving over</a> |
| [Terminals](docs/TERMINALS.md) | <a name="terminals-and-agents" href="docs/TERMINALS.md#terminals-and-agents">Terminals and agents</a>, <a name="workers-in-tmux" href="docs/TERMINALS.md#workers-in-tmux">Workers in tmux</a>, <a name="what-has-been-tested" href="docs/TERMINALS.md#what-has-been-tested">What has been tested</a> |
| [Reference](docs/REFERENCE.md) | <a name="reference"></a><a name="commands" href="docs/REFERENCE.md#commands">Commands</a>, <a name="check-or-doctor" href="docs/REFERENCE.md#check-or-doctor">check or doctor?</a>, <a name="queuejson" href="docs/REFERENCE.md#queuejson">queue.json</a>, <a name="where-the-state-is" href="docs/REFERENCE.md#where-the-state-is">Where the state is</a>, <a name="settings" href="docs/REFERENCE.md#settings">Settings</a> |
| [The design](docs/PATTERN.md) | Why pefleet is built like this |

## Changing pefleet

[CONTRIBUTING.md](CONTRIBUTING.md) says how to report a problem, how to build and test pefleet, what a change needs, and <a name="files" href="CONTRIBUTING.md#files">which files</a> in the repository are for what. [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) says how the program is layered. [CHANGELOG.md](CHANGELOG.md) says what is new.

## The name

The name is "pe", the end of the account name of the maintainer on GitHub, plus "fleet". It is also a play on Ifrit, the spirit of fire, because pefleet and Ifrit sound alike in Japanese.

## License

[MIT License](LICENSE)
