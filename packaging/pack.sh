#!/usr/bin/env bash
# Pack the two executables and the files that come with them into <out>/pefleet-<version>-<target>.tar.gz.
# The files are those of the last commit. <extensions> is pefleet-extensions, the program behind those in extensions/.
# Usage: packaging/pack.sh <version> <target> <executable> <extensions> <out>
set -euo pipefail

[ $# -eq 5 ] || { echo "usage: packaging/pack.sh <version> <target> <executable> <extensions> <out>" >&2; exit 2; }
name="pefleet-$1-$2"
root=$(cd "$(dirname "$0")/.." && pwd)
stage=$(mktemp -d)
mkdir -p "$5"

git -C "$root" archive --prefix="$name/" HEAD LICENSE extensions pipelines prompts | tar -xf - -C "$stage"
install -m 755 "$3" "$stage/$name/pefleet"
# extensions/start looks for it there, and a daemon copies it with the others.
install -m 755 "$4" "$stage/$name/extensions/pefleet-extensions"
# Without this, tar on macOS adds a file for the extended attributes of each file.
COPYFILE_DISABLE=1 tar -czf "$5/$name.tar.gz" -C "$stage" "$name"
echo "$5/$name.tar.gz"
