### What you have to do

- If you review pull requests of others with the example in `examples/review-pr`, copy its `get`, `review-pr.md` and `review-pr.json` again, so that its goals name the pull request for the follower. Older copies work as before. A goal that is at its gate already names it only after a `reject`, or once you write `{"url": "..."}` into `reviewing.json` in its state yourself.

### Added

- With `PEFLEET_FOLLOW=follow/github`, a goal that reviews a pull request of somebody else, and names it in `reviewing.json` in its state, waits for the author once you have written a comment or submitted a review there since the goal came to its gate: `list` says `others`, and `inbox` hides it. When the author answers with a comment, a review, a reply in a thread or a new commit of their own, the move is yours again, you are notified, and NEXT MOVE says that the author has answered. See "Who has the next move" in docs/OPERATING.md.

### Changed

- In `examples/review-pr`, `get` writes `reviewing.json` and prints what has been said on the pull request, also in threads of reviews. After `reject`, the agent checks its earlier findings and verdict against what the author has answered. The note of its gate says to reject the goal once the author has answered.
