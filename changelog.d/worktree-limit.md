### What you have to do

- pefleet needs git 2.33 or later now to create worktrees. Ubuntu 22.04 and later and Debian 13 have it.

### Changed

- While pefleet prepares a worktree, it is locked (`git worktree lock`), until everything is merged and copied. If a goal builds on several others, its branch appears only after the merge, so a `post-checkout` hook runs twice: first without a branch, then with it.
- If a `post-checkout` hook fails, the goal is parked as before, but `continue` no longer goes on with that worktree. It creates it again, and the hook has to succeed. If the hook has left files that git does not ignore, the reason asks you to delete the directory first.
- `adopt` refuses a worktree that pefleet has not finished.

### Fixed

- A git that hangs while it creates or removes a worktree no longer holds up all goals for ever. After 30 minutes, it is stopped. A goal that was about to start is parked with the reason, and `continue` begins anew. The questions before that have a limit of 60 seconds.
- If pefleet is stopped or killed while it prepares a worktree, the next launch no longer takes that one as it is, without the merges or the copied files. pefleet makes it anew if nothing in it would be lost, and otherwise says what to do. The same holds for a worktree whose removal was cut off.
