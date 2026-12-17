### Fixed

- When the agent of a new worker ends at once or cannot be started, and the goal is parked, pefleet closes the place that it has opened for that worker. `continue` no longer leaves an empty second place in the terminal, such as a Herdr workspace with the same label. A place in which the agent stopped at a dialog, or may still be coming, stays open.
