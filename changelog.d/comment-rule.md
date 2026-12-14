### Added

- A verdict file from a review tool can name the `commit` that was reviewed. It then counts only if the branch of the goal is still at that commit, so work that was added during the review does not pass with it. See "Gate verdicts from other tools" in the documentation.

### Changed

- If your adapter already writes a `commit` into its verdicts, it counts now. It was ignored before. It has to be the full name, as `pefleet gates` prints it, or `null`. Otherwise the verdict goes to `verdicts/ignored/`.
