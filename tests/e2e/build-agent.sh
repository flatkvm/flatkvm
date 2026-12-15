#!/usr/bin/env bash
# Builds flatkvm-agent, the program the Debian template runs as its side of
# flatkvm's protocol, at the commit the tests were written against.
#
#   build-agent.sh OUT_DIR   -> OUT_DIR/flatkvm-agent
set -euo pipefail

# The agent has no releases and its Cargo.lock is not committed, so the
# commit is pinned here; flatkvm-qemu, which it shares the protocol with, is
# pinned in flatkvm's own Cargo.toml.
AGENT_REV=e149418515290ba6f22750ff76e744f07240b038

out=$(realpath -m "$1")
src=$(mktemp -d)
git clone --quiet https://github.com/flatkvm/flatkvm-agent "$src"
git -C "$src" checkout --quiet "$AGENT_REV"
(cd "$src" && cargo build --release)
mkdir -p "$out"
install -m755 "$src/target/release/flatkvm-agent" "$out/flatkvm-agent"
