### Changed

- `pefleet doctor` asks Claude Code whether you are logged in (`claude auth status`). If not, this is among the things that stop every goal, and `doctor` ends with 1. An API key or another provider counts as a login. If it cannot tell, for example because Claude Code is older than 2.1.325, it tells you to look yourself, as before.
- If an agent in tmux has not reported in time, the reason of the parked goal also names the first-run screen and the login of Claude Code, not only the question about trusting the directory.
