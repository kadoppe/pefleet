# When to use pefleet, and when not

pefleet is for work that goes on while you are away: you queue pieces of work, called goals, programs decide what runs next, and the work stops where you want to look. If you know another tool for parallel agents, begin with [Other tools](#other-tools).

## When it is worth it

- **You have a whole plan to queue.** Goals can [wait for each other](CONCEPTS.md#dependencies-and-resources), also for a step that another one has reached, and take turns with things that exist only once, such as a test database.
- **You want to decide at certain points.** You choose the [steps](PIPELINES.md#steps-and-gates) of a goal and the [gates](GATES.md#approving-and-rejecting) between them. There you approve, or send the work back with a sentence, while other goals go on. If a goal [lands on your trunk](PIPELINES.md#landing-on-the-trunk) and more than conflicts changed after your approval, you are asked again.
- **You want the process to be the same each time.** Programs apply [fixed rules](CONCEPTS.md#who-goes-first) for who is next and [when a step is complete](CONCEPTS.md#when-a-goal-is-complete): everything is committed, the files that you named exist, and your [checks](EXTENSIONS.md#checks) pass. Without such files and checks, little more than the worker's word is left.
- **You want to talk to one session,** however many goals run. An agent can [add goals and bring you the decisions](OPERATING.md#talking-to-an-agent-about-the-queue). Only dialogs are answered in the worker's terminal.

## When it is not

- **One small change, or work that you steer all the time.** Use your agent directly.
- **You want a window for switching between a few agents.** Take Claude Squad or Conductor.
- **The agents have to talk to each other.** Take agent teams or Gas Town.
- **The work has to go on when your computer is off.** pefleet and its workers run on your machine.
- **You use another agent than Claude Code.** The shipped pipelines need it, and [no other has been tried](TERMINALS.md#terminals-and-agents).
- **You need something proven, or support.** This is a personal project. See [what has been tested, and what has not](TERMINALS.md#what-has-been-tested).

## There is no sandbox

**Workers run on your machine, with your account and the permissions that you give the agent.** A worktree keeps goals out of each other's files, and protects nothing else. A worker without permission checks could even approve its own work. pefleet never answers a permission dialog, so what should run while you are away, you have to allow beforehand. [`PEFLEET_SANDBOX`](REFERENCE.md#trying-things-in-a-sandbox) is something else: it keeps the files of a trial apart from your queues, and confines no worker.

## What it costs

pefleet itself uses no tokens: it waits, checks and hands out work without a model. The workers do, and these come on top:

- **A review by a fresh agent,** which the shipped pipelines ask for after the code is written.
- **Errands.** In the pipelines for pull requests, [watchers](EXTENSIONS.md#watching-goals-that-wait) send the worker to repair conflicts and failed checks until you run `pefleet clean`, without a limit to how often.
- **The session that looks after the queue,** if you use one.

Nobody has measured whether pefleet needs fewer tokens than another tool. [`pefleet times --tokens`](REPORTS.md#tokens) shows what your goals have used, as a lower bound.

## Other tools

This is from their own documentation, read on 2026-12-14. The first three are part of Claude Code.

| Tool | What it is | Better than pefleet for |
|---|---|---|
| [Agent teams](https://code.claude.com/docs/en/agent-teams) | A lead hands out tasks, which can depend on each other, and teammates write to each other. Experimental, off by default, and [without worktrees](https://code.claude.com/docs/en/agents#choose-an-approach) | Research, reviews, bugs with several possible causes, and features whose parts have different owners |
| [Dynamic workflows](https://code.claude.com/docs/en/workflows) | A script, which Claude writes, decides what runs next, so a program has control here too. [For an approval between stages](https://code.claude.com/docs/en/workflows#behavior-and-limits), you run each as a workflow of its own | One large job with the same step for many files, such as an audit or a migration |
| [Projects](https://code.claude.com/docs/en/claude-projects) | One conversation in which Claude starts parallel sessions and keeps track of them, in the cloud unless you let it use your computer. A public beta | Work over days that goes on without your computer |
| [Claude Squad](https://github.com/smtg-ai/claude-squad/blob/070eb9387cda2be2e64aa1a32ee81be160c457a1/README.md) | A terminal app for several sessions, each in tmux with a worktree | Working with a few agents by hand, also with Codex, Gemini or Aider |
| [Conductor](https://www.conductor.build/docs) | A Mac app that takes a task [from a workspace to a merged pull request](https://www.conductor.build/docs/concepts/workflow) | Reviewing in a window, also with Codex or Cursor. With [Conductor Cloud](https://www.conductor.build/docs/cloud), also sandboxes and shared work in a team |
| [Gas Town](https://github.com/gastownhall/gastown/blob/94cc82289d2ead275a62e1db4ef1d4ada4a1f98e/README.md) | The closest to pefleet: workflows of several steps, and a merge queue that runs checks. You tell an agent, the Mayor, what you want, and more agents watch the workers and look after the merge queue. In pefleet, programs watch the workers and decide who lands next | Large numbers of agents (it names 20 to 30), several projects under one coordinator, other agents than Claude Code, and running [in a container](https://github.com/gastownhall/gastown/blob/94cc82289d2ead275a62e1db4ef1d4ada4a1f98e/docs/docker.md) |
