### Added

- `pefleet state` prints everything about the queue as one JSON object: the goals with what each waits for, which goals it holds up and what its worker is doing, what most goals wait for, and the last hours from `.pefleet/history.jsonl`. It is for programs that show a queue. What the workers run is only in there with `--work`. See "The whole queue for other programs" in the documentation.
