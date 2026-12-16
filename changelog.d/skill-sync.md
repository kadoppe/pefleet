### Added

- After an update of pefleet, the first `pefleet wait` of each queue ends with the new event `updated`. It tells the agent that looks after the queue that its skills may be older than pefleet, and how to update and reload them. The agent asks you first. See [Skills for Claude Code](https://github.com/kadoppe/pefleet/blob/main/docs/OPERATING.md#skills-for-claude-code).
- The skills know more of what came since 0.11.0. `operate` tells you what slows your goals down, what to do when little disk space is left, and which settings can help with gates that wait for pull requests. `setup` proposes `PEFLEET_FOLLOW` if your work ends in pull requests on GitHub. `add-goals` knows how to take over work that somebody has begun, and how to keep all gates of a goal for you.
