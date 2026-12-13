### What you have to do

- **The directory of your queue must not become part of the repository while the daemon runs either.** If a pull or the landing of a goal does that, the daemon starts nothing more with the files in it, sends one notification and ends. The goals wait. `pefleet check` says what you can do. After that, look into the directory, and start the daemon again.

### Changed

- The daemon waits while another git command changes the main checkout, such as a pull or a `git commit -a` whose editor is open. After a minute, it tells you.
- `pefleet stop` works without `PEFLEET_HOME` if your `.pefleet` is part of the repository, unless git tracks `daemon.pid` or `daemon.lock` in it or the directory itself as a link or a submodule.
