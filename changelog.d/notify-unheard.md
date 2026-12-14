### What you have to do

- **Let the program in `PEFLEET_NOTIFY` end with 0 when all went well.** The log now warns you about any other exit code.

### Added

- The log has a warning when a notification may not have reached you, because the program for it is missing, fails or takes longer than 5 seconds, or because Herdr says that it has shown nothing. Before, a goal on a machine without a desktop waited and nobody was told. The warning comes once for each reason until the daemon is restarted. `PEFLEET_NOTIFY` can name a program that reaches you.
- `pefleet doctor` says if the program is missing with which the terminal shows notifications: Herdr, or `osascript` and `notify-send` for Rex and tmux.
