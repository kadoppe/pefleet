### Added

- A pipeline can mark a gate that takes only a minute with `"quick_decision": true`. Such goals come first in `inbox` and in NEEDS YOU of `top`, `list` names them below its table, and the notification says that a quick decision is needed. [Quick decisions](https://github.com/kadoppe/pefleet/blob/main/docs/PIPELINES.md#quick-decisions) says when to use it. Stop and start the daemon after the update. Until then, notifications and `wait` do not know the mark, and it is missing in the history for `insights`.
- `gates`, `wait --json` and `needs_person` in `state` have the key `quick_decision`.
- `insights` shows how much of the time at gates was for quick decisions.
