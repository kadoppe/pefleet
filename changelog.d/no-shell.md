### Fixed

- On Herdr, pefleet no longer types a request into the shell of a worker whose agent ends right after its start. Herdr can call such an agent ready while it is still starting, and the shell then ran every line of the request as a command. pefleet now types only if the agent is in the foreground and reads its terminal. It asks `ps` and `stty` for that, and types nothing if they do not work.
- If the agent of a worker has ended, the reason for the park says so and has its last words, such as an error about an argument. Before, it said that the prompt was sent twice, or only `timeout`.
