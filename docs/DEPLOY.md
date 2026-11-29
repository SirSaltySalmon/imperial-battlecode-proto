# Running the platform

The whole online side is two binaries: `ibc-coordinator` (API, job queue, ranked scheduler, ladder; one
process, one data directory) and `ibc-worker` (leases matches and plays them with `ibc`). Participants use
one more, `ibc`, from a release archive or `pip install imperial-battlecode`. This page is the operator's
guide: try it locally, put it on a server, publish releases to participants, back it up.

Worker details (spot instances, the security model, measured throughput) are in `deploy/README.md`; the
protocol between the two is `docs/JOBS.md`; releasing a patch is `docs/release.md`.

## Try it on one machine

```sh
tools/devstack.sh                        # port 18016; keeps running until Ctrl-C
tools/devstack.sh 18016 --rounds 3 --exit
```

`devstack.sh` builds the three binaries (debug), starts a coordinator and two workers, loads the patch of the
built `ibc` and the map pool, builds the eight reference bots with `ibc build`, makes each a team with a live
submission, and turns the ranked scheduler on (a round every 30 s). It waits until every team has played
`--rounds` ranked series, prints the ladder and the latest matches, and then either exits or keeps the
stack up for you to point `ibc`, a browser or the web front end at (`IBC_SERVER=http://127.0.0.1:18016`).
Everything lives in `out/devstack/` (data directory, worker caches, logs) and is wiped at the next start.
It needs bash (Git Bash on Windows), curl, and the `wasm32-wasip1` Rust target.

Both devstack workers register with the trusted registration token, so the stack runs unattended. With only
untrusted workers it would not: a share of their results (`IBC_VERIFY_FRACTION`, default 0.05, and every
tournament job) is re-run by a trusted worker before the series closes, and with no trusted worker those
series wait. On a real deployment keep at least one trusted worker running, or set `IBC_VERIFY_FRACTION=0`
if every worker is trusted.

## On a server

Pick one of the two. Both run the coordinator behind a TLS-terminating proxy (Caddy or nginx) and keep all
state in one directory.

**Docker Compose** (one box, coordinator + two trusted workers):

```sh
export IBC_ADMIN_TOKEN=$(openssl rand -hex 24)
export IBC_REGISTRATION_TOKEN=$(openssl rand -hex 24)          # for workers on other machines
export IBC_TRUSTED_REGISTRATION_TOKEN=$(openssl rand -hex 24)  # for the two workers in the file
docker compose -f deploy/docker-compose.yml up -d --build
```

`deploy/Dockerfile` has two targets: `worker` (`ibc` + `ibc-worker`) and `coordinator` (`ibc-coordinator`
plus the built replay viewer and web front end, at `/srv/viewer` and `/srv/web`, announced to the coordinator
through `IBC_VIEWER_DIR` and `IBC_WEB_DIR`: it serves the web front end at `/` and the viewer at `/viewer/`;
unknown `/v1/...` paths stay a JSON 404). The coordinator's data is the `coordinator-data` volume, mounted
at `/data`. The release archives carry the same two sites as `viewer/` and `web/` beside the binaries,
where the coordinator finds them without the variables.

**systemd** (no containers): unpack the Linux release archive and install the units it contains.

```sh
tar -xzf ibc-<version>-x86_64-unknown-linux-musl.tar.gz && cd ibc-<version>-x86_64-unknown-linux-musl
install -m 755 ibc ibc-worker ibc-coordinator /usr/local/bin/
install -m 644 ibc-coordinator.service ibc-worker.service /etc/systemd/system/
# /etc/ibc-coordinator/env: IBC_ADMIN_TOKEN=..., the registration tokens, IBC_RANKED_INTERVAL_SECS=300
systemctl enable --now ibc-coordinator
```

Workers on the same box register with the trusted token (`deploy/README.md`); rented machines boot from
`deploy/cloud-init.yaml` with the untrusted one.

### A demo on one free VM

The Compose stack with Caddy in front (`deploy/docker-compose.demo.yml`), on a free Oracle Cloud VM (Always
Free Ampere A1: 2 ARM cores, 12 GB), with no domain of your own: `<ip-with-dashes>.sslip.io` resolves to the
VM's IP and Caddy gets it a Let's Encrypt certificate. Not yet run on ARM or on a VM; the images build from
multi-arch bases and the release workflow cross-builds `aarch64`, but nothing has played a match there.

1. **The VM.** In the Oracle console, create a compute instance: shape `VM.Standard.A1.Flex` with 2 OCPUs
   and 12 GB, image Ubuntu 24.04, your SSH public key, a public IPv4 address. In its subnet's security list,
   add ingress rules for TCP 80 and 443 from `0.0.0.0/0`.
2. **The stack**, over SSH on the VM. Oracle's Ubuntu images also block those ports in the VM's own
   firewall, hence the `iptables` lines:

   ```sh
   sudo iptables -I INPUT -p tcp -m multiport --dports 80,443 -m state --state NEW -j ACCEPT
   sudo netfilter-persistent save
   sudo apt-get update && sudo apt-get install -y docker.io docker-compose-v2 docker-buildx
   git clone -b vercel-deployer https://github.com/SirSaltySalmon/imperial-battlecode-proto ibc && cd ibc
   cp deploy/demo.env.example deploy/.env && nano deploy/.env    # tokens, IBC_SITE_HOST, IBC_PUBLIC_URL
   sudo docker compose --env-file deploy/.env -f deploy/docker-compose.yml -f deploy/docker-compose.demo.yml up -d --build
   ```

   The first build compiles everything and takes a while on two cores; later ones reuse the cache.
   `https://<IBC_SITE_HOST>/healthz` answers once the coordinator is up.
3. **The teams**, from a checkout of the same commit on your own machine:
   `IBC_ADMIN_TOKEN=<from deploy/.env> tools/seed_demo.sh https://<IBC_SITE_HOST>`. It loads the patch, the
   maps and the nine reference bots as teams, as `tools/webstack_full.sh` does locally. Then sign up with the
   `IBC_ADMIN_EMAILS` address before you share the link.

The coordinator serves the web app and the viewer itself, so `https://<IBC_SITE_HOST>` is the whole site;
Vercel in front (below) only adds a nicer address. To start over, `docker compose ... down -v` deletes the
data volume (and the certificate, which Caddy fetches again).

### The sites on Vercel, the coordinator elsewhere

Vercel serves files and short-lived functions, so it cannot run the coordinator or a worker. It can serve the
two sites in front of a coordinator that runs somewhere else: `vercel.json` builds them with
`tools/vercel_build.sh` (web app at `/`, viewer at `/viewer/`) and rewrites `/v1/...` to the coordinator, so
the browser still sees one origin and the session cookie works. Set the first rewrite's `destination` to the
coordinator's public HTTPS address before deploying (the VM above: `https://<IBC_SITE_HOST>`), and the
coordinator's `IBC_PUBLIC_URL` to the Vercel address. Everyone who comes through Vercel reaches the
coordinator from Vercel's addresses, so they share the anonymous rate limit (`IBC_PUBLIC_PER_MINUTE`, raised
by the demo settings).

### Configuration

Every flag has an `IBC_*` variable (`ibc-coordinator --help`); one set to the empty string counts as unset.
The ones a deployment sets:

| Variable | Meaning |
|---|---|
| `IBC_ADMIN_TOKEN` | the organisers' bearer token (required) |
| `IBC_DATA` | data directory: `coordinator.sqlite` and `blobs/` |
| `IBC_LISTEN` | `127.0.0.1:8080` by default; `0.0.0.0:8080` in the container |
| `IBC_REGISTRATION_TOKEN`, `IBC_TRUSTED_REGISTRATION_TOKEN` | what workers register with; the trusted one gives final results and runs spot verification |
| `IBC_RANKED_INTERVAL_SECS` | seconds between ranked rounds, default 600; 0 = off, rounds only by `POST /v1/admin/ranked-batch` |
| `IBC_RANKED_BACKLOG_SECS` | between rounds, queue more ranked series while the workers have less than this much work queued, default 120; 0 = interval rounds only |
| `IBC_RANKED_CAP_SERIES`, `IBC_RANKED_CAP_OVERFLOW`, `IBC_RANKED_CAP_WINDOW_SECS` | a team starts at most 5 ranked series per 900 s, and is drawn as an opponent at most 5 past that; together the most any one team costs an idle fleet |
| `IBC_RANKED_GAMES` | games per ranked series, default 3. Any count is fair: every game swaps attack and defence at half-time, and the A/B slot alternates game by game from a coin flip on the series id |
| `IBC_DISTRIBUTION` | `distribution.json` served at `GET /v1/distribution` (below) |
| `IBC_WEB_DIR`, `IBC_VIEWER_DIR` | built web front end (served at `/`) and replay viewer (at `/viewer/`); default `web/` and `viewer/` (or their `dist/`) beside the binary, then under the working directory |

### First start

The coordinator starts empty. As the organisers (`-H "Authorization: Bearer $IBC_ADMIN_TOKEN"`):

```sh
ibc version --json                                      # the patch the workers' ibc plays
curl -X POST $S/v1/admin/patch -d '{"engine":"0.1.0","ruleset_hash":"...","wasmtime":"..."}'
for m in maps/*.ibcmap; do curl -X PUT --data-binary @$m $S/v1/admin/maps/$(basename $m .ibcmap); done
curl -X POST $S/v1/admin/teams -d '{"name":"alpha"}'    # until sign-up replaces it
```

`tools/devstack.sh` does exactly this; read it for the full sequence.

## Publishing a release to participants

A participant's `ibc` asks the server once a day what it runs (`GET /v1/distribution`) and warns when it is
older; `ibc update` prints the exact upgrade command (`pip install --upgrade "imperial-battlecode==X"`, or
the archive URL and its SHA-256 for their platform). Nothing is ever downloaded automatically.

1. The release workflow (`docs/release.md`) attaches `distribution.json` to the GitHub Release: every
   archive with its download URL and SHA-256. Locally, `cargo xtask dist --target <triple>` writes it next to
   the archives (`dist/distribution.json`; `--base-url` changes where the URLs point).
2. Put it on the server and point `IBC_DISTRIBUTION` at it: with Compose, `deploy/release/distribution.json`
   and `IBC_DISTRIBUTION=/release/distribution.json`; with systemd, a file the service can read, for example
   `/var/lib/ibc-coordinator/distribution.json` (`/etc/ibc-coordinator` is root-only).
3. The file is read on every request: replacing it publishes the new release, no restart needed.

`GET /v1/distribution` answers 404 with an explanation while `IBC_DISTRIBUTION` is unset or names a file that
does not exist yet (the coordinator warns about the latter at start), and 500 while the file is malformed. A
workspace can also pin the engine for everyone who checks it out: `ibc.toml` with `[engine] version = "x.y.z"`.

## Backups

Everything is in the data directory: `coordinator.sqlite` (teams, submissions, jobs, results, ratings) and
`blobs/` (bot modules, maps, replays, addressed by SHA-256). Workers keep nothing worth saving.

```sh
ibc-coordinator backup /var/backups/ibc-coordinator     # IBC_DATA must point at the data directory
deploy/backup.sh                                        # the same, plus retention and dated snapshots
```

`backup DIR` is safe while the coordinator runs: the database is snapshotted with SQLite's `VACUUM INTO`
(consistent, compact, no lock held for long) to `DIR/coordinator.sqlite`, then blobs are copied to
`DIR/blobs/`. Blobs never change, so only new ones are copied and an hourly backup into the same directory
is cheap. `deploy/backup.sh` also keeps the last `KEEP_SNAPSHOTS` database snapshots in
`DIR/snapshots/` and prunes old replays first (below); run it from cron or a systemd timer, then ship `DIR`
off the box with restic, rclone or rsync. With Compose: `COMPOSE="docker compose -f
deploy/docker-compose.yml exec -T coordinator" BACKUP_DIR=/data/backup deploy/backup.sh`, and copy the
volume's `backup/` out; in this mode only the latest database snapshot is kept (the image has no shell
to make dated copies), so keep dated copies on the side you copy it to.

**Restore:** stop the coordinator, copy `DIR/coordinator.sqlite` (or a snapshot, renamed) and `DIR/blobs/`
into an empty data directory, delete any `coordinator.sqlite-wal`/`-shm` left from before, start it.
Jobs that were leased at backup time are leased again once their leases expire.

## Replay retention

Replays are most of the disk (about 18 KB a match; a million matches is 18 GB) and all of them can be
regenerated: a match is a pure function of (patch, map, bots, seed), which the database keeps.

```sh
ibc-coordinator prune-replays --older-than 14 --kinds unranked [--dry-run]
```

deletes the replay blobs of finished matches of those kinds older than the given number of days. Results,
ratings and match lists stay; downloading a pruned replay answers 404. A replay shared with a match that
is kept (another kind, or a verification run of a kept match) is kept. Ranked and tournament replays are
kept unless you name them. To regenerate a pruned replay, run the match again with `ibc run` on the same
patch: the bots' modules and the map are still blobs, and the seed is in `GET /v1/matches/{id}`.
