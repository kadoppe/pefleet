### What you have to do

- If you have pipelines or files with steps of your own, take out every key that is not in the table under "Steps and gates" in the documentation, such as a comment. `add`, `adopt` and `change` refuse such a file now, and say which key it is. `pefleet check` does not look into these files. Goals that are in the queue already go on.

### Changed

- A key of a step that pefleet does not know is refused. A misspelled one such as `"chekcs"` was accepted before, and its check never ran. If a goal in the queue has such a key, `pefleet check` and `pefleet doctor` give a hint, and the goal goes on.
- A `queue.json` with another `version` than 1 is refused by every command that reads it. No pefleet has written one so far. This keeps an older pefleet from misreading the queue of a newer one.
