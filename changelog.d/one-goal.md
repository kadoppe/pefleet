### Changed

- `pefleet add --from` refuses another goal from an issue if an earlier goal from it only planned the work: it reached
  its last step, a gate, without a commit of its own. One goal with a gate after the design does both. `--again
  --after-plan` adds it all the same.
