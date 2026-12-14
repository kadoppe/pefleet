### What you have to do

- If an adapter of yours already writes a `commit` into its verdicts, look at what it writes. It was ignored before, and counts now. It has to be the full name of the commit that was reviewed, or `null`. Any other verdict goes to `verdicts/ignored/`.

### Added

- A verdict file from a review tool can name the `commit` that was reviewed. It then counts only if the branch of the goal is still at that commit, so work that was added during the review does not pass with it. See "Gate verdicts from other tools" in the documentation.
