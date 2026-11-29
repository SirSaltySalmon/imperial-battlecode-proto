# Working in this repo

Imperial Battlecode: a Battlecode-style competition platform and its game, a deterministic 2D tactical shooter
played by bots. Read `docs/RULES.md` (the game), `docs/ABI.md` (what bots see) and `docs/JOBS.md` (how matches
are dispatched) before changing anything in those areas.
Use words as `docs/GLOSSARY.md` defines them; `docs/generated/` is written by `cargo xtask docs` (never by hand).

## Layout

Three directories of crates. `platform/` serves any bot game and names none; `game/` is the shooter; `apps/`
(and `xtask`) bind the two. A platform crate depends on platform crates only, tests included: `cargo xtask
deps` fails otherwise, and `tools/platform_only.sh` builds and tests `platform/` alone. The game reaches the
platform through `ibc_game::Game` (`platform/game`); `docs/FORKING.md` says how to put another game there.

| Path | What it is |
|---|---|
| `platform/game` | The seam: the `Game` and `Rules` traits, `GameInfo`, bot limits, state hashes |
| `platform/testgame` | The smallest game behind the seam, which the platform's own tests play |
| `platform/replay` | Replay and summary formats, replay verification |
| `platform/runner` | Wasmtime host: fuel, suspend/resume, WASI shim |
| `platform/{coordinator,worker,rating}` | The online side: job queue and ladder (a library), match worker, ratings |
| `game/abi` | The frozen bot ABI. Additive changes only, and only on purpose |
| `game/engine` | The game. `world.rs`, `host.rs`, `lib.rs`, `fixed.rs`, `map.rs`, `rules.rs` are core |
| `game/engine/src/{combat,abilities,economy}` | Mechanics behind fixed seam functions (marked `SEAM`) |
| `game/sim` | Native harness: bots linked as Rust, no wasmtime. Use it for fast iteration |
| `game/cli` | The CLI's game module (not a crate): `apps/cli` compiles it in |
| `apps/cli` | The `ibc` binary |
| `apps/coordinator` | The `ibc-coordinator` binary (package `ibc-server`) |
| `sdk/`, `bots/`, `maps/`, `rules/` | SDKs, reference bots, map pool, the ruleset |

## Hard rules

- **Determinism.** In `game/engine`: integers and fixed-point only, no `f32`/`f64`, no `HashMap` iteration, no
`usize` in state or output, no clocks, no I/O, no randomness outside the seeded state. A match is a pure
function of (engine version, ruleset, map, bots, seed). If two runs differ, that is a bug, not noise.
- **Real geometry.** Distances are Euclidean, aim is a free angle, hits are swept. Do not introduce tile-distance
or 8-direction shortcuts into mechanics.
- **Rules are data.** A tunable number goes in `rules/*.toml`, not in code. Changing a rule changes the ruleset
hash, which is expected; say so in the PR.
- **Every state field is hashed.** If you add state that affects simulation, add it to the relevant `hash`
function, or replays will verify when they should not.
- **Stay in your lane.** Change mechanics inside their module and through the seams. If a seam is missing, say so
rather than reaching into core files from a feature branch.
- **Running cost matters.** Bot fuel dominates match cost, then storage. Do not add per-tick work that scales
with map area, do not store what can be recomputed from a replay, and keep always-on services to one binary.

## How to check your work

```
cargo test -p ibc-engine                                   # mechanics
cargo run -p ibc-sim --release -- league --maps maps --seeds 3   # native league, seconds
ibc run bots/rusher bots/holder --map maps/crossfire.ibcmap --seed 1 -o out/e2e
ibc replay verify out/e2e/replay.ibcr                      # re-simulates and compares state hashes
```

Run the same match twice and compare the replay files: they must be byte-identical.

## Several agents on one machine

Builds are bounded by RAM before cores; a saturated machine makes every command slow, not just cargo. Read
`docs/parallel.md` before fanning work out. In short:

- **Check with the cheapest thing that proves the change.** `cargo check -p <crate>`, then `cargo test -p <crate>`
for the crate you touched, then `ibc-sim` or `ibc-bench --backend native` for match behaviour. Only work in
`platform/runner`, `apps/cli`, `game/cli`, the services or the SDKs needs `ibc run`, the wasm goldens or a release `ibc`.
- **Workers do not run the whole-tree checks.** `cargo xtask check`, `cargo test --workspace`, `cargo xtask docs`,
`cargo xtask golden verify` and the end-to-end match run once, by whoever integrates the branches.
- **Shared work is done once and handed over.** The base commit's release binaries and its "before" bench table
are built by the orchestrator and passed to workers as paths (`IBC_BIN`, the `before` directory). They are
deterministic, so every worker would compute the same thing.
- **Every worker gets** its own `CARGO_TARGET_DIR`, `RUSTC_WRAPPER=sccache`, and a `CARGO_BUILD_JOBS` that keeps
the machine's total within its memory.
- **Wait for background jobs to notify.** No `until ...; do sleep` loops, and no foreground waits on a build.
- **Clean up when a worker's branch lands.** Each worker target directory is 4 to 8 GB and Cargo never deletes
one, so whoever integrates a branch deletes its `CARGO_TARGET_DIR` (`D:\ibc-targets\<name>`) and removes its
worktree (`git worktree remove`) once the branch is merged or dropped. Keep the branch and `D:\sccache`.
Before ending a fan-out, `git worktree list` should show only the worktrees still in use, and
`D:\ibc-targets` should hold only the targets of branches that are still open.

## Changing the game

- **Look up the known method first.** Most problems here have names (line of sight, swept collision, rating
systems, task allocation). Implement the published approach rather than inventing one.
- **Build general systems, not patches.** One movement path, one damage path, one vision test. A special case for
one map or one weapon is a smell.
- **One change at a time.** Stack two balance changes and you cannot tell which one moved the numbers.
- **Know the noise.** Games are deterministic, so vary seeds, maps and sides. Report a win rate with its sample  
size and interval; do not act on differences inside it.
- **Bad bot results might be a bot bug.** Read the replay and the logs before dropping an idea.
- **Delete what lost.** No dead switches and no commented-out code; git is the archive.
- **Nothing is in production yet.** The game has never been released, so there is no old version to stay
compatible with. Break formats, APIs, schemas and stored data freely, and do not write readers, fallbacks or
migrations for older versions. If you find one, remove it.
- **Write down what you measured.** A balance change comes with the league table before and after.

## Conventions

- Rust stable, `cargo fmt`, no new `unsafe` outside `game/abi`, `platform/runner`, `game/engine-wasm` (its C
exports) and the SDK's import layer.
- Keep files under about 800 lines and functions under about 80; split by the decision the code makes.
- Text files are LF. Maps and rules are hashed from their parsed content, not their bytes.
- Bench and match output goes under `out/` (ignored), never the repo root.
