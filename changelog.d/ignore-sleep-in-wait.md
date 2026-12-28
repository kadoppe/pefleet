### Fixed

- `pefleet wait` no longer reports a gate just because the machine slept. After wake, pefleet retries a missing follower answer once while the previous answer is still fresh. If the check keeps failing or the answer expires, `wait_changed` says why.
