### Fixed

- `split/check` no longer fails when a fix after a split went only into the last segment, or into one in the middle and from there into the later ones. It still fails if a segment lacks commits of the one before it, or if something on the branch of the goal has never reached the last segment. New is that it names files whose changes got lost from the last segment later. See "Fixes after a split" in `docs/PIPELINES.md`.
