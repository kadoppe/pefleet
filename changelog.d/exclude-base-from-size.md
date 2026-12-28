### Fixed

- `split/size` leaves out changes merged from the target, including a fetched target ahead of the local branch. It still counts edits made to resolve conflicts, separately for each part.
