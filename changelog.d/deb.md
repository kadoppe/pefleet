### Added

- Each release has a package for Ubuntu 22.04 and 24.04 and Debian 13, for arm64 and amd64: `sudo apt install ./pefleet_<version>_<arch>.deb`. It does not update itself, because there is no apt repository. To update, install the package of the new version, then run `pefleet stop` and `pefleet start`. See "Install" in the documentation.
