### Changed

- `pefleet run` ends with 0 after `pefleet stop`, and no longer with 130. So systemd with `Restart=on-failure`, or launchd with `SuccessfulExit` set to `false`, leaves it down. With launchd, this does not hold if a second `stop` had to cut off a busy daemon. After a signal from somebody else, such as Ctrl-C or `systemctl stop`, it is still 130. [Running a queue](https://github.com/kadoppe/pefleet/blob/main/docs/OPERATING.md#the-daemon) says what that means for a service manager.
