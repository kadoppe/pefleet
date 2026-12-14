# When to use pefleet, and when not

Many tools run coding agents in parallel. pefleet is for work that goes on while you are away: you queue pieces of work, called goals, programs decide what runs next, and the work stops where you want to look. If you know another tool already, begin with [Other tools](#other-tools).

## When it is worth it

- **You have a list of work, and parts of it wait for others.** Goals can [depend on each other](CONCEPTS.md#dependencies-and-resources), also on a step that another one has reached, and take turns with things that exist only once, such as a test database. So you can queue a whole plan.
- **You want to decide at certain points.** [Gates](GATES.md#approving-and-rejecting) stop a goal after its design, say, or before it gets to your main branch. You approve, or send it back with a sentence. Other goals go on meanwhile.
- **You want the process to be the same each time.** Programs apply fixed rules for who is next, who has a resource, and when to stop and ask. They also decide whether a step is complete: everything is committed, the files that you named exist, and your [checks](EXTENSIONS.md#checks) pass. If you name no files and no checks, not much more than the worker's word is left.

You compose the [pipelines](PIPELINES.md#steps-and-gates), the steps of a goal. [The rules for who goes first](CONCEPTS.md#who-goes-first) and [for when a goal is complete](CONCEPTS.md#when-a-goal-is-complete) are fixed, although you can put a goal ahead.

## When it is not

- **One small change, or work that you steer all the time.** Use your agent directly.
- **You want a window for switching between a few agents.** Claude Squad, Conductor and the agent view of Claude Code are made for that.
- **The agents have to talk to each other.** Agent teams in Claude Code and Gas Town do that.
- **The work has to go on when your computer is off.** pefleet and its workers run on your machine. Projects in Claude Code and Conductor Cloud do not need it.
- **You use another agent than Claude Code.** The shipped pipelines need Claude Code, and [no other agent has been tried](TERMINALS.md#terminals-and-agents).
- **You need something proven, or support.** This is a personal project. See [what has been tested, and what has not](TERMINALS.md#what-has-been-tested).

## There is no sandbox

**Workers run on your machine, with your account and the permissions that you give the agent.** A worktree keeps goals out of each other's files, and protects nothing else. A worker without permission checks could even approve its own work. If you need a sandbox, bring your own or use a tool that has one.

pefleet never answers a permission dialog. What should run while you are away, you have to allow beforehand.

## What it costs

pefleet itself uses no tokens: it waits, checks and hands out work without a model. The workers do, and these come on top:

- **A review by a fresh agent.** The shipped pipelines ask for one after the code is written. The `full` ones also have steps for requirements, a design and trying out the result.
- **Errands.** In the pipelines for pull requests, [watchers](EXTENSIONS.md#watching-goals-that-wait) send the worker to repair conflicts and failed checks while the goal waits for your review, and after that until you run `pefleet clean`. There is no limit to how many a goal gets.
- **A session that looks after the queue,** if you [use one](OPERATING.md#talking-to-an-agent-about-the-queue). The commands work without it.

Nobody has measured whether pefleet needs fewer tokens than another tool. [`pefleet times --tokens`](REPORTS.md#tokens) shows what your goals have used, as a lower bound.

## Other tools

This is from their own documentation, read on 2026-12-14. The first four are part of Claude Code.

| Tool | What it is | Better than pefleet for |
|---|---|---|
| [Agent view](https://code.claude.com/docs/en/agent-view) | One screen for background sessions. Those that you start there get worktrees of their own. A research preview | Several independent tasks that can start now, with nothing else to install |
| [Agent teams](https://code.claude.com/docs/en/agent-teams) | A lead hands out tasks, which can depend on each other, and teammates write to each other. Experimental, off by default, and [without worktrees](https://code.claude.com/docs/en/agents#choose-an-approach) | Research, reviews, bugs with several possible causes, and features whose parts have different owners |
| [Dynamic workflows](https://code.claude.com/docs/en/workflows) | A script, which Claude writes, decides what runs next | One large job with the same step for many files, such as an audit or a migration |
| [Projects](https://code.claude.com/docs/en/claude-projects) | One conversation in which Claude starts parallel sessions and keeps track of them, in the cloud unless you let it use your computer. A public beta | Work over days that you want to describe once, and that goes on without your computer |
| [Claude Squad](https://github.com/smtg-ai/claude-squad/blob/070eb9387cda2be2e64aa1a32ee81be160c457a1/README.md) | A terminal app for several sessions, each in tmux with a worktree | Working with a few agents by hand, also with Codex, Gemini or Aider |
| [Conductor](https://www.conductor.build/docs) | A Mac app that takes a task [from a workspace to a merged pull request](https://www.conductor.build/docs/concepts/workflow) | Reviewing in a window, and other agents such as Codex and Cursor. With [Conductor Cloud](https://www.conductor.build/docs/cloud), also sandboxes and work shared in a team |
| [Gas Town](https://github.com/gastownhall/gastown/blob/94cc82289d2ead275a62e1db4ef1d4ada4a1f98e/README.md) | A system of agents with roles, with workflows of several steps and a merge queue that runs checks | Large numbers of agents (it names 20 to 30), several projects under one coordinator, other agents than Claude Code, and running [in a container](https://github.com/gastownhall/gastown/blob/94cc82289d2ead275a62e1db4ef1d4ada4a1f98e/docs/docker.md) |

Two of them are closer to pefleet than the others:

- **Dynamic workflows** leave control to a program too. But a run [takes no input from you on the way](https://code.claude.com/docs/en/workflows#behavior-and-limits), except for permissions. For an approval between stages, you run each stage as a workflow of its own.
- **Gas Town** also takes a plan and brings the work to the main branch. You tell an agent, the Mayor, what you want, and it coordinates. A daemon can hand out the work within a limit, but agents watch the workers and look after the merge queue. In pefleet, programs watch the workers and decide who lands next. The worker of a goal merges and runs the tests, and a program then moves the branch.
