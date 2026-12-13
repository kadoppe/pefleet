### What you have to do

- **A `PEFLEET_NOTIFY` that takes longer than 5 seconds is cut off.** If yours can take longer, let it do its work in the background. What it leaves running there goes on.

### Changed

- A terminal that does not answer does not count as a worker that is gone any more. The goal stays as it is and no second agent starts in its worktree, until the terminal answers or the goal times out. `continue` refuses meanwhile, and a launch parks its goal. Before, one failed call was enough to park a goal, and `continue` could then start an agent beside the one that still ran.
- A call to the terminal that hangs does not hold up the other goals for good. It is cut off after 5 seconds, or after 2 minutes if it starts something or types a request.
