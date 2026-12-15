### Added

- With `PEFLEET_FOLLOW_APPROVES=1`, a gate opens by itself once the follower says that everything is merged, and the goal goes on as after `approve`. In `quick-pr` and `full-pr` it is then done. It is off by default, needs `PEFLEET_FOLLOW`, and never opens a gate before a step that may push. `ask-person` and `PEFLEET_APPROVE_IF=0` win over it. See [Gates that open after the merge](https://github.com/kadoppe/pefleet/blob/main/docs/OPERATING.md#gates-that-open-after-the-merge).
- `PEFLEET_STEP_APPROVED_BY` is `follower` after such a gate.

### Changed

- `pefleet list` also says that everything is merged while the worker is still on an errand.
