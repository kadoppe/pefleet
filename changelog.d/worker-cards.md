### Added

- The worker of the step before a gate writes the card for it, so `pefleet inbox` has the text as soon as the goal is at the gate. The card says that the worker wrote it. The agent that looks after your queue can replace it, and a goal without a card goes on as before. This is in every request before a gate, also in your own, see [A card for the gate](https://github.com/kadoppe/pefleet/blob/main/docs/PIPELINES.md#a-card-for-the-gate).
- pefleet starts Claude Code with the permission to run `pefleet card`, and nothing else, without asking you. Workers that were started before the update, or with `adopt`, do not have it, and neither has another agent. See [Writing a card](https://github.com/kadoppe/pefleet/blob/main/docs/OPERATING.md#writing-a-card).
- `pefleet card --goal` also takes a card while the worker is at the step before a gate.
- `pefleet card` also takes a card without JSON, in lines such as `title: ...`.
