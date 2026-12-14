### Added

- Extensions get `PEFLEET_GOAL_REJECTED_BASES`: the goals that were rejected after this one had started from their work, each with a commit.

### Fixed

- pefleet no longer offers `accept` without a warning where it would land rejected work. If a goal has started from another one with `--after ID@STEP` and that one is rejected later, `list` and the notification say so at each gate of the goal. If it gets to `land` all the same, the reason names the rejected commits and the `reject` command to use. This works for rejections from this version on.
