### Added

- `adopt --note TEXT` says what the person has to decide at the gate at which the goal is taken over. You get a notification, and `list`, `gates` and `pefleet state` show the text before the note of the gate until you approve or reject. `--park` is still only for work steps.

### Changed

- `pefleet wait` no longer ends because of a command of the same Claude Code session. What `approve`, `accept`, `continue`, `adopt` or another command has decided and printed is left out there. What happens later is told, and so is everything that a person or another agent does. `wait --json` still prints everything. So that nobody else passes for that session, checks, watchers, setup commands and `PEFLEET_NOTIFY` no longer get `CLAUDE_CODE_SESSION_ID`. See "Letting an agent look after the queue" in the documentation.
- For a goal at a gate whose worker is at a dialog during an errand, the first call of `wait` and its event `timeout` say `dialog` and no longer `gate`, as `pefleet state` does. Nobody can approve that gate before the errand has ended.
