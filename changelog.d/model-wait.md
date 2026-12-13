### Fixed

- A busy worker whose model takes long to answer no longer counts as stalled after `PEFLEET_STALL_SECS`, 5 minutes by default. It may wait as long as for a command, `PEFLEET_STALL_COMMAND_SECS`, and `list` says `waiting for the model`. This needs Claude Code 2.1.300 or later.
