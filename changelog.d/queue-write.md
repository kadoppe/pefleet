### Fixed

- If the queue cannot be written, for example because the disk is full, the goals go on by themselves once it can be. Until now, a goal that was being launched at that moment stayed `launching`, and kept its slot and its resources. You are notified once, and the log says it once and not in every round.
- If pefleet cannot remove its lock of the queue, for example on a full disk, it tries again. Until now, the lock stayed without an owner, and no goal went on until a person removed it.
