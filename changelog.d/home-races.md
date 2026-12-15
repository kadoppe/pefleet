### Fixed

- If you replace the directory of the queue while pefleet is at work, nothing from the old queue gets into the new one. Before, the daemon or a command could still write one change there, if you did it at the very moment between its last look and the write.
- You no longer hear that the queue cannot be used if you have repaired it at the moment when pefleet noticed the damage.
