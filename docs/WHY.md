# When to use pefleet, and when not

Many tools run coding agents in parallel. pefleet is for work that goes on while you are away: you queue goals, programs decide what runs next and when a step is complete, and the work stops where you want to look.

## When it is worth it

- **You have a list of work, and parts of it wait for others.** Goals can [depend on each other](CONCEPTS.md#dependencies-and-resources), also on a step that another one has reached, and take turns with what exists only once. So you can queue a whole plan.
- **You want to decide at certain points.** [Gates](GATES.md#approving-and-rejecting) stop a goal after its design, say, or before it lands. You approve, or send it back with a sentence. Other goals go on meanwhile.
- **You want the process to be the same each time.** Programs apply fixed rules for who is next, who has a resource, and when to stop and ask. The worker's word alone does not complete a step, and you can add [checks](EXTENSIONS.md#checks) of your own.

You compose the [pipelines](PIPELINES.md#steps-and-gates), but [the order of goals](CONCEPTS.md#who-goes-first) and [the basic rule for when a goal is complete](CONCEPTS.md#when-a-goal-is-complete) are fixed. And a check sees only what it looks at: the shipped `suite/ran` reads the worker's note that all tests passed, and does not run them.

## When it is not

- **One small change, or work that you steer all the time.** Use your agent directly.
- **You want a window for switching between a few agents.** Claude Squad, Conductor and agent view are made for that.
- **The agents have to talk to each other.** Agent teams do that, and pefleet does not arrange it.
- **You use another agent than Claude Code.** It may work, but [none has been tried](TERMINALS.md#terminals-and-agents).
- **You need something proven, or support.** This is a personal project. See [what has been tested, and what has not](TERMINALS.md#what-has-been-tested).

## There is no sandbox

**Workers run on your machine, with your account and the permissions that you give the agent.** A worktree keeps goals out of each other's files, and protects nothing else. A worker without permission checks could even approve its own work. If you need a sandbox, bring your own or use a tool that has one.

## What it costs

pefleet itself uses no tokens: it waits, checks and hands out work without a model. The workers do, and these come on top:

- **A review by a fresh agent.** The shipped pipelines ask for one after the code is written.
- **Errands.** In the pipelines for pull requests, [watchers](EXTENSIONS.md#watching-goals-that-wait) send the worker to repair conflicts and failed checks while you have not reviewed yet. A goal can get any number of them.
- **A session that looks after the queue,** if you [use one](OPERATING.md#talking-to-an-agent-about-the-queue). The commands work without it.

Nobody has measured whether pefleet needs fewer tokens than another tool. [`pefleet times --tokens`](REPORTS.md#tokens) shows what your goals have used, as a lower bound.

## Other tools

This is from their own documentation, read on 2026-12-14.

| Tool | What it is | Better than pefleet for |
|---|---|---|
| [Agent view](https://code.claude.com/docs/en/agent-view) in Claude Code | One screen for background sessions, which get worktrees of their own. A research preview | A few independent tasks that can start now, with nothing else to install |
| [Agent teams](https://code.claude.com/docs/en/agent-teams) in Claude Code | A lead hands out tasks, which can depend on each other, and teammates write to each other. Experimental, and [without worktrees](https://code.claude.com/docs/en/agents#choose-an-approach) | Research, reviews, and bugs with several possible causes |
| [Dynamic workflows](https://code.claude.com/docs/en/workflows) in Claude Code | A script, which Claude writes, decides what runs next | One large job with the same step for many files, such as an audit or a migration |
| [Claude Squad](https://github.com/smtg-ai/claude-squad/blob/070eb9387cda2be2e64aa1a32ee81be160c457a1/README.md) | A terminal app for several sessions, each in tmux with a worktree | Working with a few agents by hand, also with Codex, Gemini or Aider |
| [Conductor](https://www.conductor.build/docs) | A Mac app that takes a task [from a workspace to a merged pull request](https://www.conductor.build/docs/concepts/workflow) | Reviewing in a window, other agents such as Codex and Cursor, and teams and sandboxes with [Conductor Cloud](https://www.conductor.build/docs/cloud) |
| [Gas Town](https://github.com/gastownhall/gastown/blob/94cc82289d2ead275a62e1db4ef1d4ada4a1f98e/README.md) | A system of agents with roles, with workflows of several steps and a merge queue that runs checks | Many more agents at once (it names 20 to 30), several projects under one coordinator, other agents than Claude Code, and running [in a container](https://github.com/gastownhall/gastown/blob/94cc82289d2ead275a62e1db4ef1d4ada4a1f98e/docs/docker.md) |

Two of them are close to pefleet in one respect:

- **Dynamic workflows** leave control to a program too. But a run [takes no input from you on the way](https://code.claude.com/docs/en/workflows#behavior-and-limits), except for permissions. For an approval between stages, you run each stage as a workflow of its own.
- **Gas Town** also takes a plan and brings the work to the main branch. You tell an agent, the Mayor, what you want, and it coordinates. A daemon can hand out the work within a limit, but agents watch the workers and look after the merge queue. In pefleet, programs do that.
