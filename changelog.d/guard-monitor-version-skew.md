### Fixed

- Queue listeners check that the running daemon can read a new batch with gate or card conditions before saving it. `pefleet monitor status` shows the client and running reader. Keep pending batches in place and use the same queue launcher for listening, receipts and the inbox.
