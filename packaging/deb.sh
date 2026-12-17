#!/usr/bin/env bash
# Make a package for Debian and Ubuntu, <out>/pefleet_<version>_<arch>.deb, from the two executables for Linux
# and the files that come with them. The files are those of the last commit. <extensions> is pefleet-extensions, the
# program behind those in extensions/. Needs dpkg-deb.
# Usage: packaging/deb.sh <version> <target> <executable> <extensions> <out>
set -euo pipefail

[ $# -eq 5 ] || { echo "usage: packaging/deb.sh <version> <target> <executable> <extensions> <out>" >&2; exit 2; }
case "$2" in
  aarch64-unknown-linux-musl) arch=arm64 ;;
  x86_64-unknown-linux-musl) arch=amd64 ;;
  *) echo "there is no package for $2" >&2; exit 2 ;;
esac
# A "-" would begin the revision of the package. With "~", 1.2.3-rc1 is older than 1.2.3.
version=$(tr - "~" <<< "$1")
package="$5/pefleet_$1_$arch.deb"
root=$(cd "$(dirname "$0")/.." && pwd)
stage=$(mktemp -d)
trap 'rm -rf "${stage:?}"' EXIT
mkdir -p "$5"

# pefleet looks for its files next to the executable, after links.
tree="$stage/tree"
files="$tree/usr/lib/pefleet"
mkdir -p "$tree/DEBIAN" "$files" "$tree/usr/bin" "$tree/usr/share/doc/pefleet"
git -C "$root" archive HEAD extensions pipelines prompts | tar -xf - -C "$files"
install -m 755 "$3" "$files/pefleet"
install -m 755 "$4" "$files/extensions/pefleet-extensions"
ln -s ../lib/pefleet/pefleet "$tree/usr/bin/pefleet"
git -C "$root" show HEAD:LICENSE > "$tree/usr/share/doc/pefleet/copyright"

# There are no scripts for the installation, so an update leaves a daemon alone that runs, and a removal takes
# everything away.
# Without procps, which has ps, a worker that waits for a command counts as one that has stopped.
cat > "$tree/DEBIAN/control" <<CONTROL
Package: pefleet
Version: $version
Architecture: $arch
Maintainer: pefleet <https://github.com/kadoppe/pefleet/issues>
Installed-Size: $(du -sk "$tree/usr" | cut -f1)
Depends: git, procps
Recommends: jq
Suggests: gh, tmux (>= 3.2)
Section: devel
Priority: optional
Homepage: https://github.com/kadoppe/pefleet
Description: Drive parallel coding agents from a queue of goals
 pefleet gives each goal to a coding agent in a terminal, with a git worktree of
 its own, and stops at gates where a person decides.
CONTROL

# The modes must not depend on the umask here. Not every Debian can read zstd, which dpkg-deb uses on Ubuntu.
chmod -R u=rwX,go=rX "$tree"
dpkg-deb --root-owner-group -Zxz --build "$tree" "$package" >&2
echo "$package"
