### Changed

- After a long gap, `pefleet wait` no longer tells everything that has happened since the last call. If there are more than 20 events and the oldest is more than a day old, it begins with the new event `left_out`, which says how many it leaves out, since when, and where the log is. Then it tells what waits for you now, as the first call does, and what else may still matter, such as a failed errand or an error. See [Letting an agent look after the queue](https://github.com/kadoppe/pefleet/blob/main/docs/OPERATING.md#letting-an-agent-look-after-the-queue).
