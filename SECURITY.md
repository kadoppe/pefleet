# Security

## Reporting a vulnerability

**Do not open an issue for it.** Report it privately on GitHub: [Report a vulnerability](https://github.com/kadoppe/pefleet/security/advisories/new). Only you and the maintainer can read the report.

If GitHub does not offer you that form, open an issue that says only that you want to report a vulnerability, without any details.

Say which version you use (`pefleet --version`), what somebody has to do, and what they gain. Take private things out of logs and queues first.

pefleet is a personal project with a single maintainer. There is no promise of when somebody answers, or when there is a fix.

## What counts

pefleet starts agents and programs with the permissions of the person who runs it, and [adds no sandbox](README.md#before-you-run-it). So the question is not whether something dangerous can run, but **whether something happens that this person has not allowed**. For example:

- pefleet uses files from `.pefleet-project` that the person [has not allowed](docs/TEAM.md#sharing-with-a-team), or `pefleet allow` does not show all of what it allows.
- pefleet runs programs from a `.pefleet` that [came with the repository](docs/REFERENCE.md#where-the-state-is), although git tracks it and the person has not set `PEFLEET_HOME` to it.
- A name or a text that should only be data, such as that of a branch or a file, is run as a command.
- What strangers write on GitHub, such as the description of a pull request or the log of a check, gets into a request to a worker through one of the [shipped watchers](docs/EXTENSIONS.md#shipped-watchers).
- `add --from` takes an issue whose text comes, in whole or in part, from somebody who is not in `PEFLEET_TRACKER_PEOPLE`, and that [nobody in there has accepted](docs/ISSUES.md#whose-text-counts).
- A gate opens without an approval or [conditions that agree](docs/GATES.md#gates-that-open-by-themselves), although the worker has only done its normal work, such as edits, commits and merges.
- pefleet moves a branch of the person without a pipeline that [lands on the trunk](docs/PIPELINES.md#landing-on-the-trunk), or before the approval.
- pefleet itself pushes, or answers a permission dialog of an agent.

## What does not count

- **An agent does what its permissions allow,** also if a text that it has read made it do that. You choose these permissions in the settings of the agent.
- **A worker that works against you.** If it runs without permission checks, it can approve its own work, run `pefleet allow`, and change the queue and the checks.
- **Somebody who can already write to the state directory.** They can change the queue, pass gates with a [verdict](docs/GATES.md#gate-verdicts-from-other-tools), and have pefleet run their programs.
- **A program that you have configured or allowed,** such as a check, a watcher, a condition or a setup command, and what it calls in the worktree. It runs with your permissions.
- **A program that uses the login of somebody in `PEFLEET_TRACKER_PEOPLE`.** For the tracker, it is that person, so it can accept issues.
- **What the documentation describes as a limit,** under [Known limits](docs/TROUBLESHOOTING.md#known-limits) or where it explains the feature.
- **Faults in the agent, the terminal, git or the GitHub CLI.** Report these to their projects.

An ordinary bug in one of these places is still welcome as an issue. If you are not sure whether something counts, report it privately.
