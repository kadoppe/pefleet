### Added

- `y` and `n` in `pefleet inbox` approve and reject a goal at a gate, with or without a card. `n` asks what has to change. This goes to pefleet directly, so it also works while no agent runs. A yes is only for the work that you have seen: after a new commit, with a changed design or card, or without a daemon, nothing is approved, and the view says why. Until the next round, `u` takes the answer back. See [Yes and no at a gate](https://github.com/kadoppe/pefleet/blob/main/docs/OPERATING.md#yes-and-no-at-a-gate).
- `pefleet inbox` shows at which commit a goal at a gate is.

### Fixed

- A relative `PEFLEET_VERDICT_DIR` means the directory of its queue also where `pefleet inbox` shows that queue from elsewhere.
