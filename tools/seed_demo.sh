#!/usr/bin/env bash
# Loads a running, empty coordinator the way tools/webstack_full.sh loads its local one: the patch of the
# runner, the map pool, and every reference bot (bots/README.md) as its own team with a live submission. The
# ranked scheduler then plays them against each other. For a coordinator on another machine
# (docs/DEPLOY.md, "A demo on one free VM"); run it from a checkout of the commit the server was built from.
#
#   IBC_ADMIN_TOKEN=... tools/seed_demo.sh https://ibc.example.org
#   IBC=path/to/ibc     the runner to build the bots with and to read the patch from
#                       (default: target/release/ibc, built when missing)
# A second run against the same server makes a second set of teams; start from an empty data volume instead.
set -euo pipefail
URL="${1:?usage: IBC_ADMIN_TOKEN=... tools/seed_demo.sh URL}"
URL="${URL%/}"
ADMIN="${IBC_ADMIN_TOKEN:?set IBC_ADMIN_TOKEN to the admin token of the server}"
REPO="$(cd "$(dirname "$0")/.." && pwd)"
cd "$REPO"
BOTS=(idle rusher holder utility sapper retaker lurker saver forcer)

T="${CARGO_TARGET_DIR:-target}"
IBC="${IBC:-}"
if [ -z "$IBC" ]; then
  IBC="$T/release/ibc"
  [ -x "$IBC.exe" ] && IBC="$IBC.exe"
  if [ ! -x "$IBC" ]; then
    echo "[seed] building ibc (release)"
    cargo build -q --release -p ibc-cli
    [ -x "$IBC.exe" ] && IBC="$IBC.exe"
  fi
fi

curl -fsS "$URL/healthz" >/dev/null || { echo "seed_demo: $URL/healthz does not answer" >&2; exit 1; }

api() { m=$1; p=$2; shift 2; curl -fsS -X "$m" -H "Authorization: Bearer $ADMIN" "$@" "$URL$p"; }
str() { sed -n "s/.*\"$1\":\"\([^\"]*\)\".*/\1/p" <<<"$2" | head -n1; }

V="$("$IBC" version --json)"
echo "[seed] patch: engine $(str engine "$V"), ruleset $(str ruleset_hash "$V"), wasmtime $(str wasmtime "$V")"
api POST /v1/admin/patch -H 'Content-Type: application/json' \
  -d "{\"engine\":\"$(str engine "$V")\",\"ruleset_hash\":\"$(str ruleset_hash "$V")\",\"wasmtime\":\"$(str wasmtime "$V")\"}" >/dev/null
for m in maps/*.ibcmap; do api PUT "/v1/admin/maps/$(basename "$m" .ibcmap)" --data-binary "@$m" >/dev/null; done
echo "[seed] $(ls maps/*.ibcmap | wc -l | tr -d ' ') maps"

for bot in "${BOTS[@]}"; do
  "$IBC" build "bots/$bot" >/dev/null 2>&1 || { "$IBC" build "bots/$bot"; exit 1; }
  team="$(api POST /v1/admin/teams -H 'Content-Type: application/json' -d "{\"name\":\"$bot\"}")"
  curl -fsS -X POST -H "Authorization: Bearer $(str token "$team")" --data-binary "@bots/$bot/.ibc/bot.wasm" \
    "$URL/v1/submissions?language=rust&live=true" >/dev/null
  echo "[seed] team $bot with a live submission"
done
echo "[seed] done: placement series start at once; watch $URL/#/ladder"
