### Added

- A pipeline of your own in `$PEFLEET_HOME/pipelines/` can name a shipped pipeline as its `base` and say only what
  differs: checks and watchers added to a step, settings of a step changed, and steps inserted after others. The rest
  comes from the pefleet that is installed, so a new release reaches the goals that are added after it. `preview
  --pipeline` and `doctor` show where each step comes from, and a difference that no longer fits its base is refused
  with what is missing. Older versions of pefleet refuse such a file. See "On top of a shipped pipeline" in
  docs/PIPELINES.md.
