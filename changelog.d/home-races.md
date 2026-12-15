### Fixed

- If you replace the directory of the queue while pefleet is at work, no change to the old queue gets into the new one. Before, the daemon or a command could still write one change there, if you did it at the very moment between its last look and the write.
- If the disk is full by the time you have repaired a damaged queue, the log says so. Before, a launch could wait for that without a word.
- You no longer hear that the queue cannot be used if you have repaired it at the moment when pefleet noticed the damage.
