#!/usr/bin/env bash
# Proof that the platform stands alone: copies platform/ with the toolchain pin and the lock file into a
# scratch directory, without the game (game/, apps/, sdk/, bots/, maps/, rules/, fixtures/), writes a
# workspace of the platform crates only, and runs their tests there.
#
#   tools/platform_only.sh [cargo test arguments]
#
# The scratch copy is out/platform-only (replaced on every run). Builds go to $CARGO_TARGET_DIR, else
# out/platform-only-target. The worker's tests that drive a real runner need a game's `ibc` and its bots
# (IBC_RUNNER, platform/worker/tests/common), so they skip here: IBC_RUNNER and CI are unset for the run.
set -euo pipefail
REPO="$(cd "$(dirname "$0")/.." && pwd)"
cd "$REPO"
DIR=out/platform-only
TARGET="${CARGO_TARGET_DIR:-$REPO/out/platform-only-target}"

rm -rf "$DIR"
mkdir -p "$DIR"
cp -r platform "$DIR/"
cp rust-toolchain.toml Cargo.lock "$DIR/"

# The root manifest without its members and without the workspace dependencies outside platform/.
{
  printf '[workspace]\nresolver = "2"\nmembers = ["platform/*"]\n\n'
  awk '
    /^\[workspace\]$/ { skip = 1; next }
    /^\[/ { skip = 0; section = $0 }
    skip { next }
    section == "[workspace.dependencies]" && /^#/ { next }
    section == "[workspace.dependencies]" && /path = "/ && !/path = "platform\// { next }
    { print }
  ' Cargo.toml
} > "$DIR/Cargo.toml"

for gone in game apps sdk bots maps rules fixtures viewer web xtask; do
  if [ -e "$DIR/$gone" ]; then
    echo "platform_only: $DIR/$gone exists; the copy must hold the platform only" >&2
    exit 1
  fi
done

echo "[platform-only] cargo test in $DIR (target $TARGET)"
cd "$DIR"
env -u IBC_RUNNER -u CI CARGO_TARGET_DIR="$TARGET" cargo test --workspace "$@"
echo "[platform-only] OK: the platform crates build and pass their tests without the game"
