# <picture><source media="(prefers-color-scheme: dark)" srcset="docs/logo-dark.svg"><source media="(prefers-color-scheme: light)" srcset="docs/logo.svg"><img src="docs/logo.svg" width="36" height="39" alt="Logo: three lanes side by side whose tops sweep up like flames, the middle one orange"></picture> pefleet

pefleet runs several coding agents in parallel from a queue of goals. You write down the work, or let an agent do that for you, and pefleet gives each goal its own git worktree and branch, starts an agent for it in a terminal you can watch, checks the result, and moves on to the next goal.

<img src="docs/story.svg" width="838" alt="A person asks in a chat for search, a fix of dark mode and an update of the docs, and wants to see the design of search first. Three goals go on side by side. The design of search is ready, and the person is asked and says yes. The tests of dark mode fail, and its agent repairs that without asking. When all three are ready, the person is asked whether they may go into main, and says yes. The person asked once and decided twice.">

*This is a drawing, not a recording. The project and the chat are made up, and how many goals run at once is [a setting](docs/REFERENCE.md#settings).*

- **You talk to one session.** Ask for work and answer there, with the skills for [Claude Code](docs/OPERATING.md#skills-for-claude-code) or [Codex CLI](#skills-for-codex-cli). Only dialogs, such as a login or a permission, are answered in the worker's terminal.
- **Give each goal the steps it needs.** Begin a large change with a design, and a small repair [with the code](docs/PIPELINES.md#shipped-pipelines-and-checks). [Compose your own pipelines](docs/PIPELINES.md#steps-and-gates) in JSON, with [checks](docs/EXTENSIONS.md#checks) in any language, say for an investigation that ends with a report. Prompts, terminals, limits and notifications can be changed too.
- **You can queue a whole plan.** A goal can [wait for another one](docs/CONCEPTS.md#dependencies-and-resources), or only until that one reaches a step, and start from its branch before that is merged. Goals that name the same resource take turns.
- **You decide where to look.** Put gates between the steps. [Approve, or send the work back](docs/GATES.md#approving-and-rejecting) to the same worker with a sentence. Other goals can go on meanwhile.
- **What you have to decide is written down.** Before a gate, the worker is asked to write a [card](docs/OPERATING.md#writing-a-card): what it is about, what to decide, what it recommends, and what it is unsure of. You can answer all of them in one place, [`pefleet inbox`](docs/OPERATING.md#everything-that-needs-you-in-one-place), and a yes that you give there at a gate counts only for the commit that you have seen.
- **What you approved is what lands.** If the worker then changes more than files with conflicts, the shipped pipelines that [land on the trunk](docs/PIPELINES.md#landing-on-the-trunk) ask again and show the difference.
- **No LLM runs the process.** Programs decide what starts next and when a step is complete. Only the agents use [tokens](docs/REPORTS.md#tokens).

Agents do not grade themselves: after they declare a step done, the files you named have to exist, everything has to be committed, and your checks have to pass. When a goal times out, stalls or needs an answer, it waits, and pefleet [sends a notification](docs/OPERATING.md#when-a-goal-waits-for-a-person).

pefleet itself never pushes or opens pull requests. It tells the agents not to push either, except in steps that you mark with `push`, or if you [ask for it](docs/PIPELINES.md#what-a-worker-reads) when you resume or approve a goal. pefleet moves a branch of yours only if you choose a pipeline that [lands on the trunk](docs/PIPELINES.md#landing-on-the-trunk), and only after your approval, or that of [conditions that you have put into the pipeline](docs/GATES.md#gates-that-open-by-themselves).

> **Status:** a beta, and it stays one: no 1.0 is planned. It is a personal project with one maintainer, published as a small reference implementation. There is no promise of support. [What stays stable](docs/STABILITY.md) says what your scripts, checks and pipelines can rely on. It is a short list, and everything else can change with any version. pefleet also depends on details of Herdr, Rex, tmux, Orca and Claude Code that can change and break it. See [What has been tested](docs/TERMINALS.md#what-has-been-tested).

## Who it is for

Use it when you have more work than you want to hand out one prompt at a time, and you want agents to stop and wait for you at the points you choose. It is too much for one small change, or for work that needs you all the time. [When to use pefleet, and when not](docs/WHY.md) says more, and what other tools do better.

## Before you run it

**Agents run with whatever permissions you configure.** pefleet does not confine them. A worktree keeps goals out of each other's files, but it does not restrict what an agent can do on your machine.

**pefleet never answers a permission dialog.** When an agent asks for an approval, a folder trust confirmation or an answer, pefleet notifies you and leaves the dialog to you. If nobody answers, the goal is [parked](docs/OPERATING.md#a-worker-at-a-dialog). Work that should run unattended has to be allowed in the agent's own settings beforehand.

## Install

You need macOS or Linux, git, [Claude Code](https://claude.com/claude-code) or [Codex CLI for workers in Herdr or Rex](docs/TERMINALS.md#agents), and one of the terminals [Herdr](https://herdr.dev), [Rex](https://www.superlogical.com/rex), [tmux](https://github.com/tmux/tmux) and, on macOS, [Orca](docs/TERMINALS.md#workers-in-orca). The pipelines that come with pefleet and end in a pull request also need the [GitHub CLI](https://cli.github.com/). jq is only needed for extensions of your own that use it. On Linux, nobody has used pefleet with a real agent yet. [Requirements](docs/INSTALL.md#requirements) has the versions, and what was tried on Linux.

On Ubuntu and Debian, [install the package](docs/INSTALL.md#install). On Apple silicon, and on other Linux systems, use Homebrew:

```bash
brew install kadoppe/tap/pefleet
```

You can also [download an archive or build pefleet from source](docs/INSTALL.md#install). On an Intel Mac, only building from source is left. After an update, [restart the daemon](docs/INSTALL.md#updating).

For `pefleet top` or `pefleet state --html`, [install the dashboard separately](docs/INSTALL.md#dashboard). Inbox and workers need only core.

## Quick start

This makes a throwaway repository and queues one small goal. The settings file it writes lets Claude Code edit files and commit in that repository without asking. Run all of it inside a Herdr pane, or in any terminal if you use Rex or tmux. Orca has to [know the new repository](docs/TERMINALS.md#workers-in-orca) first.

```bash
mkdir pefleet-demo && cd pefleet-demo && git init

mkdir .claude
echo '{"permissions": {"allow": ["Edit", "Write", "Bash(git add:*)", "Bash(git commit:*)"]}}' > .claude/settings.json
echo '.pefleet/' > .gitignore
git add -A && git commit -m "Initial commit"

pefleet init
echo 'PEFLEET_BACKEND=herdr' >> .pefleet/pefleet.conf    # or rex, tmux or orca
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

When the goal is done, look at the result and merge it:

```bash
git show pefleet/hello
git merge pefleet/hello
```

The next round notices the merge, and removes the worktree, the branch and the goal. Then the daemon exits. See [Cleaning up](docs/WORKTREES.md#cleaning-up).

If git asks who you are, or the goal is parked, see [If the quick start stops](docs/INSTALL.md#if-the-quick-start-stops). For real work, go on with [In a repository of your own](docs/INSTALL.md#in-a-repository-of-your-own): there, a goal gets a pipeline, and waits for your approval before anything lands.

## Skills for Codex CLI

[Install the skills as one plugin](docs/OPERATING.md#skills-for-codex-cli) or use the manual links there and restart Codex. Set `PEFLEET_ORCHESTRATE_KIND=codex` in the queue's `pefleet.conf` and run `pefleet orchestrate`. Select `pefleet:operate` in the skill picker to look after the queue. To return to a closed conversation, run `pefleet orchestrate resume UUID` with its thread ID. Without the setting you get Claude Code. Choose workers separately with `PEFLEET_AGENT_KIND`.

A [real Codex worker](docs/TERMINALS.md#what-has-been-tested) has run in Herdr. Starting and resuming your own session have been tested with a stand-in only. Skill discovery was checked offline. Using the skills in a live conversation remains untested.

## Skills for Claude Code

An agent can set up your repository with you, show you pefleet with a small goal, add goals for you, look after the queue, ask you for decisions, and draft feedback about pefleet. You can also ask which feature would help with a problem, such as too many reviews.

```bash
claude plugin install pefleet --marketplace https://github.com/kadoppe/pefleet.git
```

Restart Claude Code, go to your repository, and say "Set up pefleet here" or "Show me pefleet with a small goal". Later, say what you want done, or "Take over the queue". [Talking to an agent about the queue](docs/OPERATING.md#talking-to-an-agent-about-the-queue) has more.

## Documentation

`pefleet help` lists the commands. These pages have the rest:

| Page | What is in it |
|---|---|
| [Installing](docs/INSTALL.md) | <a name="requirements" href="docs/INSTALL.md#requirements">Requirements</a>, <a name="updating" href="docs/INSTALL.md#updating">Updating</a> |
| [Examples](docs/EXAMPLES.md) | [Small fixes overnight](docs/EXAMPLES.md#small-fixes-overnight), [A feature whose design you approve](docs/EXAMPLES.md#a-feature-whose-design-you-approve), [A change that other goals wait for](docs/EXAMPLES.md#a-change-that-other-goals-wait-for), [Your tests as a check](docs/EXAMPLES.md#your-tests-as-a-check), [Goals from your issues](docs/EXAMPLES.md#goals-from-your-issues), [A team in which everybody has a queue](docs/EXAMPLES.md#a-team-in-which-everybody-has-a-queue), <a name="reviewing-a-pull-request-of-somebody-else" href="docs/EXAMPLES.md#reviewing-a-pull-request-of-somebody-else">Reviewing a pull request of somebody else</a> |
| [How it works](docs/CONCEPTS.md) | <a name="how-it-works" href="docs/CONCEPTS.md#how-it-works">How it works</a>, <a name="when-a-goal-is-complete" href="docs/CONCEPTS.md#when-a-goal-is-complete">When a goal is complete</a>, <a name="goal-status" href="docs/CONCEPTS.md#goal-status">Goal status</a>, <a name="dependencies-and-resources" href="docs/CONCEPTS.md#dependencies-and-resources">Dependencies and resources</a>, <a name="starting-at-a-reached-step" href="docs/CONCEPTS.md#starting-at-a-reached-step">Starting at a reached step</a>, <a name="who-goes-first" href="docs/CONCEPTS.md#who-goes-first">Who goes first</a>, <a name="several-places" href="docs/CONCEPTS.md#several-places">Several places</a>, <a name="putting-a-goal-first" href="docs/CONCEPTS.md#putting-a-goal-first">Putting a goal first</a>, <a name="how-long-resources-are-held" href="docs/CONCEPTS.md#how-long-resources-are-held">How long resources are held</a> |
| [Pipelines](docs/PIPELINES.md) | <a name="steps-and-gates" href="docs/PIPELINES.md#steps-and-gates">Steps and gates</a>, <a name="what-a-worker-reads" href="docs/PIPELINES.md#what-a-worker-reads">What a worker reads</a>, <a name="prompt-files-and-rules" href="docs/PIPELINES.md#prompt-files-and-rules">Prompt files and rules</a>, <a name="shipped-pipelines-and-checks" href="docs/PIPELINES.md#shipped-pipelines-and-checks">Shipped pipelines and checks</a>, <a name="landing-on-the-trunk" href="docs/PIPELINES.md#landing-on-the-trunk">Landing on the trunk</a> |
| [Goals from issues](docs/ISSUES.md) | [Switching it on](docs/ISSUES.md#switching-it-on), <a name="whose-text-counts" href="docs/ISSUES.md#whose-text-counts">Whose text counts</a>, [What an issue should say](docs/ISSUES.md#what-an-issue-should-say), [An issue is taken once](docs/ISSUES.md#an-issue-is-taken-once), [A check of your own](docs/ISSUES.md#a-check-of-your-own), [Another tracker](docs/ISSUES.md#another-tracker) |
| [Gates](docs/GATES.md) | <a name="approving-and-rejecting" href="docs/GATES.md#approving-and-rejecting">Approving and rejecting</a>, <a name="gates-that-open-by-themselves" href="docs/GATES.md#gates-that-open-by-themselves">Gates that open by themselves</a>, <a name="shipped-conditions"></a><a name="conditions-of-your-own"></a><a name="when-they-are-asked"></a><a name="switching-it-off"></a><a name="what-has-opened"></a><a name="gate-verdicts-from-other-tools" href="docs/GATES.md#gate-verdicts-from-other-tools">Gate verdicts from other tools</a> |
| [Write an extension: checks and watchers](docs/EXTENSIONS.md) | [Your first check](docs/EXTENSIONS.md#your-first-check), [Share it](docs/EXTENSIONS.md#share-it), <a name="checks" href="docs/EXTENSIONS.md#checks">Checks</a>, <a name="watching-goals-that-wait" href="docs/EXTENSIONS.md#watching-goals-that-wait">Watching goals that wait</a>, <a name="shipped-watchers" href="docs/EXTENSIONS.md#shipped-watchers">Shipped watchers</a> |
| [Running a queue](docs/OPERATING.md) | <a name="talking-to-an-agent-about-the-queue" href="docs/OPERATING.md#talking-to-an-agent-about-the-queue">Talking to an agent about the queue</a>, <a name="a-policy-for-new-goals" href="docs/OPERATING.md#a-policy-for-new-goals">A policy for new goals</a>, <a name="changing-a-goal-in-the-queue" href="docs/OPERATING.md#changing-a-goal-in-the-queue">Changing a goal in the queue</a>, <a name="the-daemon" href="docs/OPERATING.md#the-daemon">The daemon</a>, <a name="when-a-goal-waits-for-a-person" href="docs/OPERATING.md#when-a-goal-waits-for-a-person">When a goal waits for a person</a>, <a name="a-worker-at-a-dialog" href="docs/OPERATING.md#a-worker-at-a-dialog">A worker at a dialog</a>, <a name="merging-what-you-have-allowed" href="docs/OPERATING.md#merging-what-you-have-allowed">Merging what you have allowed</a>, <a name="letting-an-agent-look-after-the-queue" href="docs/OPERATING.md#letting-an-agent-look-after-the-queue">Letting an agent look after the queue</a>, <a name="feedback-about-pefleet" href="docs/OPERATING.md#feedback-about-pefleet">Feedback about pefleet</a> |
| [When something is in the way](docs/TROUBLESHOOTING.md) | <a name="dealing-with-a-parked-goal" href="docs/TROUBLESHOOTING.md#dealing-with-a-parked-goal">Dealing with a parked goal</a>, <a name="stall-detection" href="docs/TROUBLESHOOTING.md#stall-detection">Stall detection</a>, <a name="known-limits" href="docs/TROUBLESHOOTING.md#known-limits">Known limits</a> |
| [Times, tokens and reports](docs/REPORTS.md) | <a name="where-the-time-goes" href="docs/REPORTS.md#where-the-time-goes">Where the time goes</a>, <a name="finding-the-bottleneck" href="docs/REPORTS.md#finding-the-bottleneck">Finding the bottleneck</a>, <a name="the-queue-on-the-whole-screen" href="docs/REPORTS.md#the-queue-on-the-whole-screen">The queue on the whole screen</a>, <a name="the-whole-queue-for-other-programs" href="docs/REPORTS.md#the-whole-queue-for-other-programs">The whole queue for other programs</a>, <a name="tokens" href="docs/REPORTS.md#tokens">Tokens</a> |
| [Worktrees](docs/WORKTREES.md) | <a name="worktrees" href="docs/WORKTREES.md#worktrees">Worktrees</a>, <a name="starting-point" href="docs/WORKTREES.md#starting-point">Starting point</a>, <a name="cleaning-up" href="docs/WORKTREES.md#cleaning-up">Cleaning up</a>, <a name="copying-untracked-files" href="docs/WORKTREES.md#copying-untracked-files">Copying untracked files</a>, <a name="running-a-setup-command" href="docs/WORKTREES.md#running-a-setup-command">Running a setup command</a>, <a name="working-on-a-pull-request-that-exists" href="docs/WORKTREES.md#working-on-a-pull-request-that-exists">Working on a pull request that exists</a>, <a name="taking-over-existing-work" href="docs/WORKTREES.md#taking-over-existing-work">Taking over existing work</a> |
| [Teams](docs/TEAM.md) | <a name="sharing-with-a-team" href="docs/TEAM.md#sharing-with-a-team">Sharing with a team</a>, <a name="what-wins" href="docs/TEAM.md#what-wins">What wins</a>, <a name="settings-of-a-project" href="docs/TEAM.md#settings-of-a-project">Settings of a project</a>, <a name="what-allow-does-not-cover"></a><a name="moving-over" href="docs/TEAM.md#moving-over">Moving over</a> |
| [Terminals](docs/TERMINALS.md) | <a name="terminals-and-agents" href="docs/TERMINALS.md#terminals-and-agents">Terminals and agents</a>, <a name="workers-in-tmux" href="docs/TERMINALS.md#workers-in-tmux">Workers in tmux</a>, <a name="workers-in-orca" href="docs/TERMINALS.md#workers-in-orca">Workers in Orca</a>, <a name="what-has-been-tested" href="docs/TERMINALS.md#what-has-been-tested">What has been tested</a> |
| [What stays stable](docs/STABILITY.md) | [What you can rely on](docs/STABILITY.md#what-you-can-rely-on), [What is no break](docs/STABILITY.md#what-is-no-break), [Not yet](docs/STABILITY.md#not-yet), [Never](docs/STABILITY.md#never) |
| [Reference](docs/REFERENCE.md) | <a name="reference"></a><a name="commands" href="docs/REFERENCE.md#commands">Commands</a>, <a name="check-or-doctor" href="docs/REFERENCE.md#check-or-doctor">check or doctor?</a>, <a name="queuejson" href="docs/REFERENCE.md#queuejson">queue.json</a>, <a name="where-the-state-is" href="docs/REFERENCE.md#where-the-state-is">Where the state is</a>, <a name="settings" href="docs/REFERENCE.md#settings">Settings</a> |
| [The design](docs/PATTERN.md) | Why pefleet is built like this |

## Changing pefleet

[CONTRIBUTING.md](CONTRIBUTING.md) says how to report a problem, how to build and test pefleet, what a change needs, and <a name="files" href="CONTRIBUTING.md#files">which files</a> in the repository are for what. [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) says how the program is layered. [CHANGELOG.md](CHANGELOG.md) says what is new.

## The name

The name is "pe", the end of the account name of the maintainer on GitHub, plus "fleet". It is also a play on Ifrit, the spirit of fire, because pefleet and Ifrit sound alike in Japanese.

## License

[MIT License](LICENSE)
