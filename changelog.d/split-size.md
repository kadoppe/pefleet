### What you have to do

- If you want to keep the size at which the step `split` of `full-pr` divided the work, about 1000 changed lines with everything counted, write this into `$PEFLEET_HOME/rules/split.md`: ``Decide only by the size whether to split: up to about 1000 changed lines in `git diff --shortstat {{base}}...{{branch}}`, use a single segment. Above that, look for parts, whatever the change is.``

### Changed

- The step `split` of `full-pr` makes smaller pull requests. The guide is now about 500 changed lines, and no longer 1000, but tests, generated files and documents do not count. A smaller change is split too if it mixes concerns. A change that only deletes, moves or replaces mechanically stays in one, and so does one without a part that is safe to release on its own. [Shipped pipelines and checks](https://github.com/kadoppe/pefleet/blob/main/docs/PIPELINES.md#shipped-pipelines-and-checks) says more.
