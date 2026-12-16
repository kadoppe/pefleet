### What you have to do

- Only if you use another agent than Claude Code, have taken over a worker with `adopt`, or update while workers run: allow the agent to write `notes.md` in the directory of its goal, `$PEFLEET_HOME/goals/<goal ID>`, or answer its dialog once and use `pefleet continue` if the goal is parked. All other workers get this permission from pefleet, except with [a few unusual paths](https://github.com/kadoppe/pefleet/blob/main/docs/OPERATING.md#what-pefleet-allows-a-worker).

### Added

- Every step and errand asks the worker for notes about what it decided, what it left out and what it could not check, also if your project has its own requests. They go into `notes.md` in the directory of the goal, and are no condition for completion. See [Notes of the worker](https://github.com/kadoppe/pefleet/blob/main/docs/PIPELINES.md#notes-of-the-worker).
- pefleet starts Claude Code with the permission to read and write this one file without asking you.
