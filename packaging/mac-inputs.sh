#!/usr/bin/env bash
# A review of the extension outside tests is valid only for these inputs.
# See CONTRIBUTING.md before changing the digest. Never refresh it in CI.
set -euo pipefail
export LC_ALL=C
sha() { shasum -a 256 | awk '{print $1}'; }
audit() {
  git ls-tree -z HEAD -- crates/pefleet-extensions extensions examples/extensions tests \
    .cargo rust-toolchain rust-toolchain.toml crates/pefleet/Cargo.toml crates/pefleet-kernel/Cargo.toml \
    crates/pefleet/build.rs crates/pefleet-kernel/build.rs .github/actions/bash-3.2 \
    .github/workflows/ci.yml .github/workflows/release.yml packaging/mac-tests.sh \
    packaging/mac-proof.sh packaging/github.sh packaging/expected-tree.sh .github/workflows/daily.yml
  git show HEAD:Cargo.toml | sed '/^\[workspace.package\]$/,/^\[/s/^version = "[0-9.]*"$/version = "local"/'
  git show HEAD:Cargo.lock | sed -E '/^name = "pefleet(-extensions|-kernel)?"$/{
    n
    s/^version = "[0-9.]*"$/version = "local"/
  }'
}
reviewed=ebb9a381176d39534b679073bd568e34ac897ee2bb7468e9a6c6a23bd0971b23
digest=$(audit | sha)
if [ "${1:-}" = audit ]; then echo "$digest"; exit 0; fi
[ "$digest" = "$reviewed" ]
git diff --quiet HEAD --
target=aarch64-apple-darwin
[[ "$RUNNER_OS" = macOS && "$RUNNER_ARCH" = ARM64 && -n "$ImageOS" && -n "$ImageVersion" ]]
[[ "$(rustc -vV | sed -n 's/^host: //p')" = "$target" ]]
[[ "$(env bash -c 'echo "$BASH_VERSION"')" = 3.2.* ]]
for name in $(compgen -e); do
  case "$name" in
    CARGO_BUILD_*|CARGO_PROFILE_*|CARGO_TARGET_*|CARGO_ENCODED_RUSTFLAGS|RUSTFLAGS|RUSTC|RUSTC_*|RUSTDOCFLAGS) exit 1 ;;
  esac
done
dir=$PWD
while :; do
  [ ! -e "$dir/.cargo/config" ] && [ ! -e "$dir/.cargo/config.toml" ] || exit 1
  [ "$dir" != / ] || break
  dir=$(dirname "$dir")
done
home=${CARGO_HOME:-$HOME/.cargo}
[ ! -e "$home/config" ] && [ ! -e "$home/config.toml" ] || exit 1
cargo metadata --locked --no-deps --format-version 1 | jq -e '
  ([.packages[].name]|sort) == ["pefleet","pefleet-extensions","pefleet-kernel"] and
  ([.packages[]|select(.name=="pefleet-extensions")|.targets[]|[.name,.kind,.test]]|sort)
    == [["outside",["test"],true],["pefleet-extensions",["bin"],true]]' >/dev/null

# Versions and sources are pinned above. Check feature unification as well.
features() {
  # Cargo separates workspace members with blank lines, absent for -p.
  cargo tree --locked --prefix none --format '{lib} {f}' "$@" | sed '/^$/d; s/ (\*)$//' | sort -u
}
native=$(features --workspace)
explicit=$(features --workspace --target "$target")
split=$(
  {
    features -p pefleet --target "$target" || exit 1
    features -p pefleet-extensions --target "$target" || exit 1
  } | sort -u
)
native_split=$({ features -p pefleet || exit 1; features -p pefleet-extensions || exit 1; } | sort -u)
[ "$native_split" = "$native" ] && [ "$native" = "$explicit" ] && [ "$explicit" = "$split" ] || exit 1
{
  printf '%s\n' "$digest" "$RUNNER_OS" "$RUNNER_ARCH" "$ImageOS" "$ImageVersion" \
    "$target" 'v2 test locked default features' "$explicit"
  sw_vers
  xcrun --show-sdk-version
  rustc -vV
  cargo -Vv
  env bash -c 'echo "$BASH_VERSION"'
  git --version
  jq --version
} | sha
