# Forking: another game on this platform

This repository is a competition platform for bot games (bots are wasm modules metered by fuel; matches are
dispatched to workers, replayed, rated and laddered) and one game played on it, a tactical shooter. The two
are kept apart on purpose, so that a fork can delete the shooter and put its own game in its place. This page
says how.

## The three directories

| Directory | What it holds | May depend on |
|---|---|---|
| `platform/` | Everything that serves any game and names none: the seam (`ibc-game`), the bot runner (`ibc-runner`, Wasmtime), replays (`ibc-replay`), the coordinator library (`ibc-coordinator`), the match worker (`ibc-worker`), ratings (`ibc-rating`), and the test game (`ibc-testgame`) | `platform/` only, tests included |
| `game/` | The shooter: engine, bot ABI, native harness, bench, map tool, combat lab, and the CLI's game module (`game/cli`, not a crate) | anything |
| `apps/` | The binaries that put a game on the platform: `apps/cli` (the `ibc` command) and `apps/coordinator` (package `ibc-server`, binary `ibc-coordinator`). `xtask` at the root is on this side too | anything |

`cargo xtask deps` enforces the rule by directory: a workspace member outside the three (and `xtask`) is an
error, and so is any path dependency of a platform crate on a crate outside `platform/`.

Outside the crates, these belong to the shooter: `sdk/` (bot SDKs), `bots/` (reference bots), `maps/` (the
map pool), `rules/` (the ruleset), `viewer/` (the browser replay viewer and map editor), `fixtures/golden/`,
`fixtures/sample.ibcr` and `fixtures/exceptions/`, and the game's docs (`docs/RULES.md`, `docs/rules/`,
`docs/ABI.md`, `docs/PARTICIPANTS.md`, `docs/maps.md`, `docs/PLAY.md`, `docs/hillclimb.md`, `docs/generated/`).
The rest (`web/`, `deploy/`, `packaging/`, `tools/platform_only.sh`, the other docs) is the platform's, with
the exceptions listed under "What else names the shooter".

## The steps

1. **Delete the shooter.** Remove `game/`, `sdk/`, `bots/`, `maps/`, `rules/`, `viewer/`, the game fixtures
   above and the game's docs. `platform/` and `apps/` stay.
2. **Write your game as a crate under `game/`,** say `game/arena`. It implements two traits of `ibc-game`
   (`platform/game/src/lib.rs`, where every method is documented):
   - `ibc_game::Rules`: every tunable number as data, built in (`builtin`), hashed (`hash`), the bot limits
     (`limits`: memory, stack and the per-language fuel and memory rows), and the source texts a replay
     carries so it can be re-simulated (`sources`, `from_sources`).
   - `ibc_game::Game`: one match. Versions, the wasm import module bots call, the host calls
     (`host_calls`: name, arity, fuel, handler), turn order and fuel per unit, `step`, the result, state
     hashes, the inputs a replay records (`take_recorded`, `apply_recorded`, `recorded_json`), and the JSON
     a viewer or tool reads (`frame_json`, `summary_json`). A game is a pure function of (engine version,
     rules, scenario, bots, seed): integers only, no clocks, no I/O.

   Export the game type as `pub type Entry = YourGame;` at the crate root. The platform calls the text a match
   is played in a scenario and never parses it; a game played without maps answers `scenario_hash("")` with
   a hash, a game that needs one with an error.
3. **Point the apps at it.** In the root `Cargo.toml`, change the one line
   `the-game = { package = "ibc-engine", path = "game/engine" }` to your crate, and drop the shooter's other
   entries (`ibc-abi`, `ibc-engine`, `ibc-engine-wasm`, `ibc-sim`, `ibc-maptool`). `apps/coordinator` needs
   nothing else: it describes `the_game::Entry` as a `GameInfo` and runs the coordinator library.
4. **Write the CLI's game module,** `game/cli/mod.rs`. `apps/cli` compiles it in with
   `#[path = "../../../game/cli/mod.rs"] mod game;` and reaches it only through these items:

   | Item | Used for |
   |---|---|
   | `pub type TheGame = the_game::Entry;` | every match, replay and upload check of `ibc` |
   | `pub enum Command` (`clap::Subcommand`) and `pub fn run(Command) -> anyhow::Result<()>` | the game's own subcommands, beside the platform's (the shooter's is `ibc play`) |
   | `pub fn scenario_name(text: &str) -> String` | the name `ibc view`'s replay library lists for a scenario |
   | `pub struct ViewArgs` (`clap::Args`) and `pub struct ViewRoutes` (`Default`, `new(&ViewArgs, root: &Path) -> anyhow::Result<Self>`, `page() -> Option<&'static str>`, `notes() -> Vec<String>`, `get(&self, path: &str) -> Option<view::Response>`, `post(&self, &view::Request) -> Option<view::Response>`) | the options and routes the game adds to `ibc view` (the shooter's map editor) |
   | `pub fn sdk_files() -> Vec<embedded::KitFile>`, `pub const SDK_DIRS`, `pub const SDK_CRATES` | what `ibc init` writes under `.ibc/`, and the crate names no bot may take |
   | `pub fn doc_files() -> Vec<KitFile>`, `pub const GUIDE`, `pub fn starting_files()` | the docs `ibc init` refreshes, the guide it names, the files it writes once |
   | `pub fn maps()`, `pub fn default_map()`, `pub const MAP_EXT` | the scenario pool `ibc init` writes, the default for `ibc run`, the file extension `ibc maps pull` uses |
   | `pub enum Template` (`clap::ValueEnum`, `Default`), `pub fn bot_files(name, Lang, Template) -> Vec<(String, String)>`, `pub fn cpp_headers()` | the bots `ibc new` writes, and the headers `ibc build` gives a C++ bot |

   `game/cli/participant_kit_files.rs` lists the repository files packed into `ibc` for these
   (`const GAME_KIT: &[(&str, &str)]`, read by `apps/cli/build.rs`). The shooter's `game/cli/` shows each
   item at work. In `apps/cli/Cargo.toml`, replace the module's own dependencies (`ibc-abi`, `ibc-maptool`)
   with yours, and replace or delete the three `[[test]]` entries for `game/cli/tests/`.
5. **Say whether games have scenarios.** The coordinator plays every game on a map of its pool by default;
   for a game without maps start it with `--scenarios none` (`IBC_SCENARIOS=none`, `docs/JOBS.md`).
6. **Replace what else names the shooter** (next section), or delete it.

## What else names the shooter

- `xtask`: `golden` (the golden matches in `fixtures/golden`), `engine-wasm` (the viewer's engine build),
  `docs` (pages generated from `rules/*.toml` and the ABI crate) and `patch-id` (versions and ruleset hash
  from `ibc_engine`) are the shooter's, and so are `xtask/Cargo.toml`'s dependencies on its crates. `dist`
  ships the shooter's docs, `maps/` and the viewer beside the binaries (`xtask/src/dist_contents.rs`).
  `check` and `deps` are the platform's.
- `tools/`: `bench.sh`, `ab.sh`, `balance.sh`, `loadout.sh` and `lab.sh` run the shooter's bench and combat
  lab. `devstack.sh`, `webstack.sh` and `webstack_full.sh` boot the platform but seed it with the shooter's
  maps and bots, and build its viewer. `platform_only.sh` is the platform's.
- The apps' tests that use the shooter: `apps/coordinator`'s pin its `GameInfo` and upload-check its
  exception bots; `apps/cli`'s `tests/debug_build.rs`, the submit test of `tests/remote.rs` and the replay
  test of `src/view.rs` read `sdk/rust`, `fixtures/golden/bots/idle.wasm`, `maps/` and `fixtures/sample.ibcr`.
- `platform/worker`'s tests that drive a real runner (`tests/e2e.rs`, `tests/runners.rs`, `tests/worker.rs`;
  they run only when `IBC_RUNNER` names a built `ibc`) and its `mock-coordinator` example build bots from
  `bots/` and read maps from `maps/`: point them at your bots and scenarios.
- CI (`.github/workflows/`): the `wasm` job of `ci.yml`, `docs.yml`, `viewer.yml`, `determinism.yml`, the
  native goldens in `ci.yml`'s check job, and the engine and viewer builds of `release.yml`.
  `deploy/Dockerfile` builds the shooter's engine for the viewer it serves at `/viewer/`.
- The web front (`web/`): the home page text (`web/src/pages/home.ts`) says what the game is, the page title
  is in `web/index.html`, and match pages link replays to the viewer at `/viewer/` (`web/src/format.ts`).
  The rest of it (teams, submissions, ladder, scrims, tournaments, maps or none) is the platform's API.

## The test game

`platform/testgame` (`ibc-testgame`) is the smallest game behind `ibc_game::Game`: two teams of units on a
line, scoring for standing on the far half, with five host calls (one public input, one private input, a
debug drawing), team memory, fuel bursts, a language table and a scenario that may be empty. The platform's
own tests play it, so they need no real game. It is also a worked example of everything a game provides, in
a few hundred lines: start there. (It exports its game as `TestGame`, not `Entry`, because no app links it.)

## How to check

```
cargo xtask deps            # every crate in platform/, game/ or apps/; platform crates on platform crates only
bash tools/platform_only.sh # platform/ copied alone (no game/, apps/, sdk/, bots/, maps/, rules/) builds and passes its tests
cargo test --workspace      # your game, its CLI module and the apps
```
