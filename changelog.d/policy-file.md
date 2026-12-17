### What you have to do

- If `$PEFLEET_HOME/policy.md` exists, `add` and `adopt` now refuse a goal without `--fits REASON`. Move the file away
  if it is not meant as a policy for new goals, and give `--fits` in scripts that add goals there.

### Added

- A policy for new goals: with `$PEFLEET_HOME/policy.md`, `add` and `adopt` print it and refuse a goal without a reason
  why it fits, given with `--fits REASON`. The goal keeps the reason in the key `fits`, which `state` and `gates` show,
  and `fits.jsonl` keeps a line for each reason. `check` says when a policy is in force.
