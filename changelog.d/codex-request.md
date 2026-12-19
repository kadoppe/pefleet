### Fixed

- A worker of Codex CLI, in Herdr or Rex, no longer counts as one that got its request because its status changed
  while Codex was coming up. pefleet now looks for the request in the records of Codex, types it once more if Codex has
  recorded no message, and parks the goal at once with "the agent has recorded no message with the request" if it is not
  there after that, with the last lines of the screen in the log. Before, such a worker went on without its request, and
  without a transcript, until a nudge minutes later.
