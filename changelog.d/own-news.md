### Changed

- `pefleet wait` no longer ends because of a command of the same Claude Code session. What `approve`, `accept`, `continue`, `adopt` or another command has decided and printed is left out there. What happens later is told, and so is everything that a person or another agent does. `wait --json` still prints everything. See "Letting an agent look after the queue" in the documentation.
- For a goal at a gate whose worker is at a dialog during an errand, the first call of `wait` and its event `timeout` say `dialog` and no longer `gate`, as `pefleet state` does. Nobody can approve that gate before the errand has ended.
