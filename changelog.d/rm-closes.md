### What you have to do

- `pefleet rm` now also ends the worker of the goal and removes its worktree, see below. If a script of yours, or you, go on using the worker or the worktree after `rm`, use `pefleet rm ID --keep`. Files in the worktree that git ignores, such as build output or a local `.env`, are deleted with it.

### Changed

- `pefleet rm` closes the place of the worker that pefleet has started for the goal, such as its workspace in Herdr. Before, the worker went on there, and nothing said so. It also removes the worktree if nothing in it is uncommitted and no commit is only there. Otherwise it keeps the worktree, and says why and what you can do. The branch always stays, and so does work that was taken over with `adopt`. The goal leaves the queue in any case, also if the terminal does not answer. [Removing a goal](https://github.com/kadoppe/pefleet/blob/main/docs/WORKTREES.md#removing-a-goal) has the details.

### Added

- `pefleet rm ID --keep` takes a goal out of the queue and leaves its worker and its worktree as they are, as `rm` did before.
