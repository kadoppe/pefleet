### Added

- `pefleet insights` looks at a period, by default the last 24 hours, and shows what goals under way waited for, which step had it, and how full the slots were. Where the answer is known, it suggests a change: drop a step that a later one repeats, let the last step begin beyond the limit, or raise the limit or leave it. `--json` is for agents and other programs. See "Finding the bottleneck" in `docs/REPORTS.md`.
- `.pefleet/history.jsonl` says with which `PEFLEET_PLACES` a daemon began.
