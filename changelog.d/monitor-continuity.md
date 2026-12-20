### Added

- With monitoring on, one host can use `pefleet wait --follow --json` to receive queue events in batches. Confirm collection with `pefleet monitor ack ID`. Unconfirmed batches survive disconnects and block competing queue waits. The daemon warns about stalled delivery and `pefleet monitor status` shows pending work and the last receipt.
