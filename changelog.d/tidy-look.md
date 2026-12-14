### Fixed

- `pefleet list`, `pefleet tidy` and the log of the daemon no longer say that work is `not in main any more` or `not in main yet`, or that its branch is gone, when another pefleet has just cleaned up after that goal. The work was in `main` all the time. They also no longer say `not in main` or `it has no commits` only because git did not answer.
- If the branch of a goal that you have cleaned is merged while the same round cleans up after other goals, it is deleted, and no longer kept as not merged.
- If you remove a worktree by hand at the moment when pefleet does, that is no longer reported as `kept`.
