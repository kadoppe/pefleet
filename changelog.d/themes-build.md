### What you have to do

- Restart the daemon after the update, before you use a focus. An older one does not know themes, and goes on starting goals in the order of the queue.

### Added

- Goals can have a theme, and you can say which themes go first: `pefleet add ID "..." --theme inbox`, and `pefleet focus fixes,inbox`. Goals of these themes then go before others, also those that you add later, so you need not put each one first. Landings and goals under way still go before new ones, and `urgent` goes before every theme. `pefleet focus` shows what is in focus and what the goals of each theme are doing, and `pefleet focus --off` brings back the order of the queue. Without a focus, the order is as before. See [Themes and the focus](https://github.com/kadoppe/pefleet/blob/main/docs/CONCEPTS.md#themes-and-the-focus).
- `pefleet change ID --theme NAME` gives a goal another theme, and `--no-theme` takes it away.
- `pefleet list` has a column THEME if a goal in the queue has a theme, and says below the table what is in focus. `top` and `inbox` show the theme of a goal too, and `state` has the keys `focus`, and `theme` and `focus_place` for each goal.
- `pefleet insights` says for each theme how long its goals worked, waited, and were at gates or parked. The history keeps the theme from this version on.

### Changed

- `--first` and `--ahead-of` do not go past a theme in focus. For a goal outside of the focus, `--first` means first among those outside. The answer says which goals go first all the same, and that a change of the focus or `urgent` helps. Without a focus, both work as before.
