### Added

- `pefleet monitor watch` sends short batch notices to the conversation looking after a queue. After reconnecting, the operator can read the full batch with `pefleet monitor pending ID` using the ID from the replayed notice. The operate skill explains how to reconnect in local Claude Code and how to catch up when idle wake is unavailable.
