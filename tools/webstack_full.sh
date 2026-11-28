#!/usr/bin/env bash
# The website stack of tools/webstack.sh, with every reference bot in the pool (bots/README.md) as its own
# team with a live submission, so the ranked scheduler plays them against each other and you can watch the
# ladder, the ratings and the matches fill in on the website. Serves the web app at http://127.0.0.1:18101/
# and the viewer at /viewer/, with two workers playing the matches. Data is wiped on every start.
#
#   tools/webstack_full.sh [--no-build] [--interval SECS] [--workers N]
#   --no-build      skip the build step on later runs (binaries, viewer and web app already built)
#   --interval S    seconds between full ranked scheduler rounds (default 30)
#   --workers N     workers to start, two matches each (default 2)
# The terminal prints the ladder every 30 s. Ctrl+C stops everything.
set -euo pipefail
REPO="$(cd "$(dirname "$0")/.." && pwd)"
BUILD=1
INTERVAL=30
WORKERS=2
while [ $# -gt 0 ]; do
  case "$1" in
    --no-build) BUILD=0; shift ;;
    --interval) INTERVAL="$2"; shift 2 ;;
    --workers) WORKERS="$2"; shift 2 ;;
    -h|--help) sed -n '2,11p' "$0"; exit 0 ;;
    *) echo "webstack_full: unknown argument $1 (see --help)" >&2; exit 2 ;;
  esac
done
cd "$REPO"
PORT=18101; URL="http://127.0.0.1:$PORT"; D=out/stack-full; BIN=$D/bin; ADMIN=local-admin
T="${CARGO_TARGET_DIR:-target}"
BOTS=(idle rusher holder utility sapper retaker lurker saver forcer)

if [ "$BUILD" = 1 ]; then
  echo "[stack] building ibc, coordinator and worker (release)"
  cargo build -q --release -p ibc-cli -p ibc-coordinator -p ibc-worker
  echo "[stack] building the engine wasm, the viewer and the web app"
  cargo build -q -p ibc-engine-wasm --release --target wasm32-unknown-unknown
  (cd viewer && npm ci --silent && npm run -s build >/dev/null)
  (cd web && npm ci --silent && npm run -s build >/dev/null)
fi
# Run copies so a later cargo build cannot replace a running binary.
rm -rf "$D"; mkdir -p "$BIN"
cp "$T/release/ibc.exe" "$T/release/ibc-coordinator.exe" "$T/release/ibc-worker.exe" "$BIN/"
IBC="$BIN/ibc.exe"
for bot in "${BOTS[@]}"; do
  echo "[stack] ibc build bots/$bot"
  "$IBC" build "bots/$bot" >"$D/build-$bot.log" 2>&1 || { cat "$D/build-$bot.log" >&2; exit 1; }
done

PIDS=()
trap 'for p in "${PIDS[@]}"; do kill "$p" 2>/dev/null || true; done; taskkill //F //IM ibc-worker.exe >/dev/null 2>&1; taskkill //F //IM ibc-coordinator.exe >/dev/null 2>&1; echo "[stack] stopped"' EXIT

IBC_DATA=$D/data IBC_LISTEN=127.0.0.1:$PORT IBC_ADMIN_TOKEN=$ADMIN IBC_ADMIN_EMAILS=admin@example.test \
  IBC_REGISTRATION_TOKEN=local-untrusted IBC_TRUSTED_REGISTRATION_TOKEN=local-trusted \
  IBC_RANKED_INTERVAL_SECS=$INTERVAL IBC_WEB_DIR=web/dist IBC_VIEWER_DIR=viewer/dist \
  "$BIN/ibc-coordinator.exe" > $D/coordinator.log 2>&1 &
PIDS+=($!)
for _ in $(seq 100); do curl -fsS $URL/healthz >/dev/null 2>&1 && break; sleep 0.2; done
curl -fsS $URL/healthz >/dev/null || { cat $D/coordinator.log; exit 1; }

api() { m=$1; p=$2; shift 2; curl -fsS -X "$m" -H "Authorization: Bearer $ADMIN" "$@" "$URL$p"; }
str() { sed -n "s/.*\"$1\":\"\([^\"]*\)\".*/\1/p" <<<"$2" | head -n1; }
num() { sed -n "s/.*\"$1\":\(-\{0,1\}[0-9][0-9.]*\).*/\1/p" <<<"$2" | head -n1; }
V="$("$IBC" version --json)"
api POST /v1/admin/patch -H 'Content-Type: application/json' \
  -d "{\"engine\":\"$(str engine "$V")\",\"ruleset_hash\":\"$(str ruleset_hash "$V")\",\"wasmtime\":\"$(str wasmtime "$V")\"}" >/dev/null
for m in maps/*.ibcmap; do api PUT "/v1/admin/maps/$(basename "$m" .ibcmap)" --data-binary "@$m" >/dev/null; done
for bot in "${BOTS[@]}"; do
  team="$(api POST /v1/admin/teams -H 'Content-Type: application/json' -d "{\"name\":\"$bot\"}")"
  curl -fsS -X POST -H "Authorization: Bearer $(str token "$team")" --data-binary "@bots/$bot/.ibc/bot.wasm" \
    "$URL/v1/submissions?language=rust&live=true" >/dev/null
done
echo "[stack] ${#BOTS[@]} teams with live submissions: ${BOTS[*]}"

for i in $(seq "$WORKERS"); do
  "$BIN/ibc-worker.exe" --coordinator $URL --registration-token local-trusted --name "local-$i" --runner "$IBC" \
    --cache "$D/worker-$i" --concurrency 2 --poll-ms 1000 > "$D/worker-$i.log" 2>&1 &
  PIDS+=($!)
done

print_ladder() {
  printf '\n[stack] ladder at %s\n%-5s %-10s %8s %-11s %6s %5s %7s %6s\n' "$(date +%H:%M:%S)" \
    rank team rating tier games wins losses draws
  curl -fsS "$URL/v1/ladder" 2>/dev/null | tr '{' '\n' | { grep '"rank"' || true; } | while IFS= read -r row; do
    name="$(str name "$row")"; [ -n "$name" ] || name="$(str team_name "$row")"
    tier="$(str tier "$row")"
    grep -q '"provisional":true' <<<"$row" && tier="Provisional"
    rating="$(num rating "$row")"
    printf '%-5s %-10s %8s %-11s %6s %5s %7s %6s\n' "$(num rank "$row")" "$name" "${rating:--}" "${tier:--}" \
      "$(num games "$row")" "$(num wins "$row")" "$(num losses "$row")" "$(num draws "$row")"
  done
}

echo
echo "[stack] ready: open $URL/   (sign up as admin@example.test for the organisers' pages)"
echo "[stack] placement series start at once, then ranked rounds every ${INTERVAL}s; logs in $D/; Ctrl+C to stop"
while :; do sleep 30; print_ladder; done
