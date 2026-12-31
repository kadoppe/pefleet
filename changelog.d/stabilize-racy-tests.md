### Fixed

- Slack mentions `status` and `drafts` can read the new state when the listener replaces it during a read.
- The daemon no longer warns too early about uncollected queue events if the machine sleeps during a round.
