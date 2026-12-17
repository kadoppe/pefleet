#!/usr/bin/env bash
# Install a package, use it as a person who is not root, and remove it. It changes the system, so run it only in a
# container that is thrown away, as root:
#   docker run --rm -v "$PWD/dist:/packages:ro" -v "$PWD/packaging/try-deb.sh:/try.sh:ro" ubuntu:24.04 \
#     bash /try.sh /packages/pefleet_1.2.3_arm64.deb 1.2.3
# Usage: packaging/try-deb.sh <package> <version>
set -euo pipefail

[ $# -eq 2 ] || { echo "usage: packaging/try-deb.sh <package> <version>" >&2; exit 2; }
[ -e /.dockerenv ] && [ "$(id -u)" = 0 ] || { echo "this is only for root in a Docker container" >&2; exit 2; }
fail() { echo "FAILED: $*" >&2; exit 1; }
export DEBIAN_FRONTEND=noninteractive

# Without this option, it ends with 0 although no server has answered.
apt-get update -qq -o APT::Update::Error-Mode=any -o Acquire::Retries=3
# Only what the package requires, to see that this is enough
apt-get install -y -qq --no-install-recommends "$1"

useradd --create-home person
as_person() { (cd /home/person && runuser -u person -- env HOME=/home/person "$@"); }
version=$(as_person pefleet --version)
[ "$version" = "pefleet $2" ] || fail "the version is $version"
version=$(as_person /usr/lib/pefleet/extensions/pefleet-extensions --version)
[ "$version" = "pefleet-extensions $2" ] || fail "the version of the extensions is $version"
# A goal without pull requests, so this needs neither GitHub nor its CLI. It ends with 0 only if its program is found.
as_person env PEFLEET_GOAL_STATE=/home/person /usr/lib/pefleet/extensions/github/conflicts || fail "github/conflicts does not run"
as_person git init -q work
in_work() { as_person env -C work "$@"; }
in_work pefleet init
# `check` finds the prompts and checks of the pipeline only if the files are in their place.
in_work pefleet add hello "Say hello" --pipeline quick-pr
found=$(in_work pefleet check)
echo "$found"
[[ "$found" == "OK: "* ]] || fail "check does not say OK"
# There is no terminal and no agent, so this ends with 1.
found=$(in_work pefleet doctor) || true
echo "$found"
[[ "$found" == *"settings and queue (1 goal)"* ]] || fail "doctor does not find the queue in order"

apt-get remove -y -qq pefleet
left=$(find / -xdev -path /home/person -prune -o -name '*pefleet*' -print)
[ -z "$left" ] || fail "this is left after the removal: $left"
echo "The package works, and nothing is left of it"
