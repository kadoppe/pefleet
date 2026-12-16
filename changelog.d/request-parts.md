### What you have to do

- If the prompt of a goal, a step or a rule of yours, or a check or a watcher of your own, asks the worker to push, give that step `"push": true` in its pipeline. The request now says that pefleet's own rules at its end count above everything else, so "Do not push" there wins over your text. The same goes for a prompt that sends the worker to another branch, which needs `"any_branch": true`, and for a rule against the card for a gate.

### Added

- Each request says that the ground rules of pefleet count above everything else in it. That for a step also says that otherwise the later part counts if two contradict each other. [What a worker reads](https://github.com/kadoppe/pefleet/blob/main/docs/PIPELINES.md#what-a-worker-reads) lists the parts, who writes each, what a project can replace or add to, and what a prompt of your own has to keep if it takes the place of a shipped one.

### Changed

- With `continue` and `approve --tell`, you can allow a push in a step without `push`, if your text asks for it in so many words. This counts until the next request. An agent that looks after your queue can do that too.
- A worker without a worktree is now told whether it may push. Before, its request said nothing about that.
