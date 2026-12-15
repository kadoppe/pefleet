### Added

- `pefleet extension run github/mergeable --goal ID` says whether the next pull request of a goal may be merged, at which commit, and if not, why. `github/merge` merges exactly that commit, after you have allowed it, and changes nothing else. Nothing is merged unless you or your agent call it. A reviewer who was asked and has not answered stops the merge, and the approval of a bot counts only if `PEFLEET_GITHUB_MERGE_BOTS` names it. [Merging what you have allowed](https://github.com/kadoppe/pefleet/blob/main/docs/OPERATING.md#merging-what-you-have-allowed) has all conditions. All of this can still change.
- The skill `operate` shows you which goals can be merged, merges those that you name, and reports what is left for you to do.

### Changed

- The request for the step `pr` tells the worker to write what a person has to do before and after the merge into `before-merge.md` and `after-merge.md`, in the directory of the goal. This also reaches goals in the queue that have not come to that step yet.
