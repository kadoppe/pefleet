### Fixed

- A goal is no longer parked at once if its agent could not start for a reason that may pass: its program is being replaced, as when Claude Code updates itself, or the terminal took too long or gave no answer in the middle of the start. pefleet waits for a minute and tries once more, and the log says so. If that fails too, the goal is parked as before. It starts no second agent if the first one may be there after all. `PEFLEET_START_RETRY_SECS` sets another time. See [An agent that does not start](https://github.com/kadoppe/pefleet/blob/main/docs/TROUBLESHOOTING.md#an-agent-that-does-not-start).
- In Herdr, pefleet does not type the command of the agent again while something still runs in the pane after a start that took too long.
