### Added

- With `PEFLEET_CARD_LANGUAGE=Japanese` in `pefleet.conf`, or any other language, the agent that looks after your queue writes cards in that language. `pefleet card --language` tells it which one, and the skill `operate` lets it ask. The texts of pefleet itself stay English.
- `pefleet top --terminal-colors` shows the queue in the colors that you have chosen for your terminal, as `inbox` does now.

### Changed

- `pefleet inbox` uses the background, the text color and the palette of your terminal, and no longer colors of its own. So it fits a light scheme as well as a dark one. What you must not miss has a `!` before it, also in the printed form.
