#!/usr/bin/env bash
# Take only files of the tested commit, from their own artifacts. Neither a
# checksum file nor a second upload can choose a path to read or overwrite.
set -euo pipefail
[ $# -eq 2 ] && [[ "$1" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ && "$2" =~ ^[0-9a-f]{40}$ ]] || exit 2
version=$1 commit=$2
mkdir dist
take() {
  local file="artifacts/$commit-$1/$2"
  [ -f "$file" ] && [ ! -L "$file" ] || { echo "Missing $file" >&2; exit 1; }
  cp "$file" dist/
}
for target in aarch64-apple-darwin aarch64-unknown-linux-musl x86_64-unknown-linux-musl; do
  take "$target" "pefleet-$version-$target.tar.gz"
done
take aarch64-unknown-linux-musl "pefleet_${version}_arm64.deb"
take x86_64-unknown-linux-musl "pefleet_${version}_amd64.deb"
take checksums SHA256SUMS
take checksums notes.md
cd dist
[ -s notes.md ]
export LC_ALL=C
# Match the exact manifest written by release.yml, including file count.
if command -v sha256sum >/dev/null; then
  sha256sum ./*.tar.gz ./*.deb | sed 's|\./||' | cmp - SHA256SUMS
  sha256sum --check SHA256SUMS
else
  # macOS contributors
  shasum -a 256 ./*.tar.gz ./*.deb | sed 's|\./||' | cmp - SHA256SUMS
  shasum -a 256 --check SHA256SUMS
fi
