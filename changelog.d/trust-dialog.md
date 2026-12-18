### Changed

- A goal whose Claude Code stops at its question whether to trust the folder says so in `list` and `inbox`: if you trust the repository, say so once in the worker's terminal, which the reason names, and then use `continue`. It is still parked there.
- `add` warns when a goal is the first of the queue in a repository other than that of the queue, because its agent may stop at that question as it starts. The goal is added all the same.
