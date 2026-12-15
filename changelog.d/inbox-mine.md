### Changed

- With a follower (`PEFLEET_FOLLOW`), `pefleet inbox` lists a gate only if the next move is yours. Those that wait for others, for CI or for their worker are hidden. The first line says how many and why, and `h` shows them. Without a terminal, they have a line each at the end. Without a follower, every gate is listed as before.
- `inbox` shows what the follower has said about a gate, such as who wants changes on which pull request, and warns if that is old or the follower is broken.
- `pefleet card --goal` says if `inbox` hides the goal, so that an agent does not wait for an answer to what nobody sees.
