### What you have to do

- If you name a new queue only with `PEFLEET_HOME`, and want to see it in `pefleet top --all` and `pefleet inbox` from elsewhere, start its daemon once without the variable. "Several queues" in `docs/REPORTS.md` says where. Queues that these views already show stay there.

### Added

- `--everywhere` for `pefleet inbox`, `pefleet top` and `pefleet state` shows all your queues, also where `PEFLEET_HOME` names one that is not in the list of them.

### Changed

- If `PEFLEET_HOME` names a queue that is not in the list of your queues, `pefleet inbox`, `pefleet top --all` and `pefleet state --all` show only this queue and its cards. They run no other `pefleet.conf`, and a line says that there are others. The daemon of such a queue no longer puts it into the list. So somebody who tries something in a new directory, such as an agent, does not reach your real queues.
