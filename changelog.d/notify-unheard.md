### Added

- The log has a warning when a notification may not have reached you, because the program for it is missing, fails or takes longer than 5 seconds. Before, a goal on a machine without a desktop waited and nobody was told. The warning comes once for each reason until the daemon is restarted. `PEFLEET_NOTIFY` can name a program that reaches you. If you have one already, let it end with 0 when all went well.
- `pefleet doctor` says if `osascript` and `notify-send` are both missing and the terminal needs one of them for notifications.
