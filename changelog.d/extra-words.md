### What you have to do

- If a script of yours gives `init`, `list`, `ls`, `check`, `doctor`, `next`, `gates`, `start`, `stop`, `tick`, `run`, `help` or `--version` any more words, take them out. They were ignored before, and now the command fails with exit code 1. An empty word, as from `"$ID"` without an ID, counts too.

### Changed

- Every command refuses a word too many and an option that it does not know before it does anything, and shows its usage or the right command. `pefleet stop ID` used to stop the whole daemon, and `pefleet init --help` created a queue. Now `stop ID` names the commands that end a single goal.
- What is nothing but an option, such as `--force` or `-h`, is no longer taken for the text of `add`, `adopt`, `change --prompt`, `reject` and `continue`. `pefleet continue ID --force` used to send `--force` to the worker.
- `pefleet clean ID --force` no longer cleans up the goal before it refuses the rest.
