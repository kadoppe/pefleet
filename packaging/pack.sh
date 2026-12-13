#!/usr/bin/env bash
# Pack an executable and the files that come with it into <out>/pefleet-<version>-<target>.tar.gz.
# The files are those of the last commit.
# Usage: packaging/pack.sh <version> <target> <executable> <out>
set -euo pipefail

[ $# -eq 4 ] || { echo "usage: packaging/pack.sh <version> <target> <executable> <out>" >&2; exit 2; }
name="pefleet-$1-$2"
root=$(cd "$(dirname "$0")/.." && pwd)
stage=$(mktemp -d)
mkdir -p "$4"

git -C "$root" archive --prefix="$name/" HEAD LICENSE extensions pipelines prompts | tar -xf - -C "$stage"
install -m 755 "$3" "$stage/$name/pefleet"
# Without this, tar on macOS adds a file for the extended attributes of each file.
COPYFILE_DISABLE=1 tar -czf "$4/$name.tar.gz" -C "$stage" "$name"
echo "$4/$name.tar.gz"
