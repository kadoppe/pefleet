### Fixed

- Slack mentions `status` and `drafts` can read the new state when the listener replaces it during a read.
- The daemon accounts for sleep during a round before warning about uncollected queue events or starting a new grace period after collection.
