### What you have to do

- If you use `PEFLEET_WORKTREE_COPY` or `--copy`, look whether the branches that your goals start from ignore these paths. If one does not, for example because the line in `.gitignore` is not committed yet, the path is no longer copied, and the worker starts without it. `untracked file not copied` in the log names it. Commit the line if it belongs to the project, or add it to `.git/info/exclude` in your main checkout, which counts for every branch.
- If `git status` in a worktree of a goal shows a file that pefleet has copied there, such as `.env`, the worker can commit it. Add it to `.git/info/exclude` as well, and look whether it is in a commit already.

### Fixed

- A file that `PEFLEET_WORKTREE_COPY` or `--copy` names, such as `.env`, is copied only if git also ignores it in the new worktree. Before, only the `.gitignore` of the original checkout counted, so with a branch that has another one, the goal had uncommitted changes and the worker could commit a secret.
- A directory that is copied, also because of `.worktreeinclude`, has to be ignored itself there. Before, the rule `cache/*` was enough, although `!cache/.env` can take some of it back.
- A `.gitignore` with lines that begin with `!` is copied only within a directory that is ignored itself. Git could stop ignoring other copied files otherwise.
- Nothing is copied through a link that the branch has in place of a directory, because it could lead out of the worktree.
