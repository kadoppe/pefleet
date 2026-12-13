### Added

- Workers can run in [Orca](https://github.com/stablyai/orca), with `PEFLEET_BACKEND=orca` or `add --backend orca`. This is for Claude Code on macOS. You add the repository to Orca yourself, and `doctor` says what is missing. The README says what to decide before you start Orca for the first time. If you quit Orca, the workers go on, and pefleet waits until it is back.
