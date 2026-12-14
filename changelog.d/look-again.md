### Added

- A goal that is parked in `land` so that you look again no longer has to keep all others from landing. With `"gate_again_min": 10` in the step, it goes back to the gate before it if nobody looks within 10 minutes, and gives up its resources. `list` says what to look at, and `approve` also approves what the worker has added. No shipped pipeline has the key. An older version ignores it. See "Back to the gate" in `docs/PIPELINES.md`.
- `pefleet gates` has the key `look`: why a goal has come back to its gate, or `null`.
