#!/usr/bin/env bash
# The two static sites in one folder, for a host that serves files only (Vercel) while the coordinator runs
# elsewhere: the web app at the root and the viewer under viewer/, the layout the coordinator itself serves.
# `vercel.json` runs this as its build and rewrites /v1 to the coordinator (docs/DEPLOY.md).
#
#   tools/vercel_build.sh        # writes out/vercel/
# Needs node and, for the viewer's engine build, cargo: without one it installs rustup and the pinned toolchain.
set -euo pipefail
REPO="$(cd "$(dirname "$0")/.." && pwd)"
cd "$REPO"
OUT=out/vercel

if ! command -v cargo >/dev/null 2>&1; then
  echo "[vercel] installing rustup and the toolchain of rust-toolchain.toml"
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain none
  export PATH="$HOME/.cargo/bin:$PATH"
  rustup toolchain install
fi

echo "[vercel] building the engine wasm, the viewer and the web app"
cargo build -q --release --locked -p ibc-engine-wasm --target wasm32-unknown-unknown
(cd viewer && npm ci --silent && npm run -s build)
(cd web && npm ci --silent && npm run -s build)

rm -rf "$OUT"
mkdir -p "$OUT/viewer"
cp -r web/dist/. "$OUT/"
cp -r viewer/dist/. "$OUT/viewer/"
echo "[vercel] wrote $OUT"
