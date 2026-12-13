### What you have to do

- **A check or watcher with `# pefleet-needs:` no longer runs if something in that line is missing.** It counts as broken, so a check parks the goal, and a condition leaves the gate to you. Before, only `doctor` read the line. `pefleet doctor` says what is missing. If your program finds what it needs outside of the `PATH` of pefleet, take that out of the line. The same goes for anything other than names with blanks between them, whole paths and `pefleet>=VERSION`.

### Added

- A check or watcher can name the version of pefleet that it needs: `# pefleet-needs: jq pefleet>=0.7`.

### Changed

- `add`, `adopt` and `check` refuse a goal with a check, watcher or condition that is not executable, and say how to repair it. Before, the goal was parked after the worker had done its work. Goals that are in the queue already go on.
- The message about a broken check or watcher names the file and where its output is. If the program wrote no errors, it quotes the standard output. `no such file` says where pefleet has looked, and a program that took too long names the setting for its limit.
