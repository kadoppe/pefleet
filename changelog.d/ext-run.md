### Added

- `pefleet extension run` tries a check or a watcher without a goal, and says what pefleet would do with its answer. With `--goal`, it uses the worktree of a goal and a copy of its state directory. Nothing in pefleet changes, but the program itself runs for real.
- A check or watcher that changes something can say so: `# pefleet-changes: sends a mail`. `extension run` then refuses it without `--for-real`. `trunk/land` and `github/pr` have this line. If you have your own copy of one of them, add it.
- The lines `# pefleet-needs:` and `# pefleet-changes:` may be indented, and the blank after `#` may be missing.
