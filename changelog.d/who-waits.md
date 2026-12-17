### Changed

- With a follower, the first call of `pefleet wait`, and the call after a long gap, leave out the gates where others or their worker have the next move, as `inbox` does, and say on the standard error how many. Its event `timeout` names them apart after those that wait for a person.
- With a follower, NEEDS YOU in `pefleet top` leaves out these gates too, and counts them in a dim line, or with `+N elsewhere` in the small view. `pefleet state` has the new key `waits_elsewhere` of each goal.
- With a follower, `pefleet list` says `others` or `its worker` under WAITING-ON only where `inbox` hides the gate too. Where a watcher asks for you, or the worker has got no errand for long, it says `you`.
- With a follower, `pefleet insights` counts the time at gates where others or the worker had the next move on a line OTHERS, and in a column OTHERS of THEME, and no longer under PERSON. The line about cards without an answer says how many of them were at such gates. `insights --json` has `others_secs`, `worker_secs` and `elsewhere` in `person`, `others_secs` in each theme and `unanswered_elsewhere` in `cards`. `gate_secs` is still all of the time at gates.
- `history.jsonl` records what the follower says at gates, with a key `next` on lines at a gate, a new line `turn` when only that changes, and a key `follows` on the line `run`. An older pefleet passes over all of it.
