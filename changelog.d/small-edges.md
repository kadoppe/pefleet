### Fixed

- An option that stands where the value of another one is missing is refused, as in `pefleet add a TEXT --base --first`. Before, the goal got the base `--first` and was not put first. Only `--agent-args` still takes a value that looks like an option. For a file whose name begins with `-`, write `./` before it.
- Names and other values from a pipeline are printed with their control characters escaped if `add`, `adopt`, `change`, `check` or the daemon finds something wrong with them. Such a name could change what the terminal shows, or look like another line.
- `adopt` no longer waits for ever for a git that does not answer, for example about a repository on a network disk. After 60 seconds for a question, it changes nothing and says so. `change` leaves out what the branch will start from then. `doctor` waits 10 seconds, and lists the repository among the things to look at yourself.
- A goal goes on in its worktree although a tag has the same name as its branch. Before, it was parked with "the existing worktree is on another branch".
