### Changed

- A goal is no longer parked at once when its worker asks for an approval or an answer. You get a notification, and the goal is parked only if the dialog is still there after 3 minutes. Claude Code refuses some commands by itself after 2 minutes, and the worker then goes on. If you answer in time, you do not need `continue`. `PEFLEET_DIALOG_SECS` sets another limit, and `0` parks at once as before. A dialog at the start of a worker, or in front of the next request, still parks the goal at once.
- `list` shows `at a dialog for 1m20s`, and `wait` has a new event, `dialog`. `pefleet state` has `dialog` as a new value of `why` in `needs_person`, and `pefleet top` marks such a goal with `?`.
