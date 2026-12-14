### Changed

- `pefleet allow` refuses a version of the project's files if one of its pipelines has a key that pefleet does not know, and says which. Before, only `add` refused the pipeline, after everybody had allowed it. What you have allowed already stays in use.

### Fixed

- If `queue.json` cannot be read while the daemon runs, for example because a comma is missing after an edit or because a newer pefleet has written it, you are notified once, and the log has one entry. Before, the daemon wrote about 12 lines in every round and told nobody, while all goals stood still. It goes on by itself when the file is repaired. A file that is just being saved does not count.
