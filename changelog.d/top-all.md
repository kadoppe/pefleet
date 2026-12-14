### Added

- `pefleet top --all` shows all your queues in one view, and `tab` shows one of them alone. pefleet knows a queue from the first start of its daemon with this version, which leaves a note in `~/.local/state/pefleet/queues`. So restart your daemons once. `pefleet state --all` prints the same queues as JSON. See "Several queues" in the documentation.
- `pefleet state` has `queue.call`, which says how to call pefleet for this queue.
