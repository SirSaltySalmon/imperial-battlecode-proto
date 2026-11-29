# Replays (`.ibcr`, format 3)

A replay holds everything needed to re-simulate a match without the bots: the scenario (for the shooter, the
map), the rules, the seed and the inputs of every tick, with the state hashes after every step. Next to that
it carries what each team's bots produced that is not a simulation input: logs, fuel per turn and debug
drawings. That part is private to the team, and a replay can be redacted so it only has one team's private
data, or none.

The container is the platform's and knows no game: an input is the game's own bytes under the unit that made
it, marked public or private, and a reader re-simulates it with a game that implements `ibc_game::Game`
(`ibc_replay::verify::<G>`). What the shooter puts in those bytes is under [The shooter's
inputs](#the-shooters-inputs).

Code: `crates/replay` (format, verification, redaction), `crates/runner` (recording), `crates/engine/src/game.rs`
(the shooter's inputs and rules sources), `crates/engine-wasm` (the viewer's loader).

## What is public and what is private

| In every replay | Private to the team (removed by redaction) |
|---|---|
| scenario, rules, seed, result | private inputs: for the shooter, memory writes (`MemWrite`: team, draft and buy scope) |
| every public input of both teams, in order: for the shooter, every action (`Act`) | the team's memory hash per tick |
| bot crashes (`Fault`) | logs: what each unit wrote to `ibc.log`, stdout or stderr, per turn |
| the world hash per tick | fuel used per turn, and whether the turn ran out of fuel |
| | debug drawings (`debug_draw`) per tick |
| | the bot's name and module hash in the header (they would let others count the team's versions); a redacted side reads `A` or `B` and an empty hash |

Every action stays public, so behaviour can be watched and imitated; what is protected is intent (memory and
logs). Workers see both modules, so this assumes trusted workers.

## Inputs

A tick's inputs are what re-simulation needs to reach the state the bots left, and no more: what the game
accepted (`Game::take_recorded`), in the order it must be re-applied (`Game::apply_recorded`). A call the game
refused changed nothing, so it is not stored. A private input may change only its team's memory hash (below),
which is what lets a replay drop it and still verify. A fault splits a tick: what came before it is stored
before the `Fault` event.

### The shooter's inputs

- `Act`: every action `act` accepted, in order. A unit gets at most 64 accepted actions a tick
  (`ibc_engine::MAX_ACTS`, docs/ABI.md). Public.
- `MemWrite`: for each team and scope it wrote, one write of the bytes as the team's writes left them, from the
  lowest to the highest byte any of them touched, under the unit that wrote last. Memory never feeds the
  simulation, so how the bytes got there does not matter. That is at most one scope's size per team and tick
  (64, 1,024 or 256 bytes), however many calls the bots made. `ibc replay records` lists these, not the calls.
  Private.

A tick's actions come first, then its memory writes; neither depends on the other. Since a fault splits a
tick, such a tick can hold two writes per team and scope. The bytes of each (`Input::into_recorded`):

```text
Act       0x00, varint kind, zigzag a, b, c
MemWrite  0x01, varint scope, varint off, then the bytes written (the rest of the input)
```

## Split state hash

The per-tick hash is three numbers (`ibc_game::StateHashes`):

- `world`: every state field that affects simulation and that no private input can change;
- `memory[0]`, `memory[1]`: what one team's private inputs can change (for the shooter, its team, draft and
  buy memory).

The shooter's memory is read by bots and never by the simulation, so a replay without one team's memory writes
still re-simulates to the same world. Verification checks the world hash on every tick and the memory hash of
every team that is not redacted. Tampering with a kept team's memory write fails verification; removing a
team's writes only verifies if the file says that team is redacted, and then nothing about its memory is
claimed. `Game::state_hash()` (summaries, goldens) is the three combined with FNV-1a.

Logs, fuel and debug drawings never feed any hash. The shooter's `World::step` discards debug drawings, so the
runner takes them with `Game::take_debug()` before stepping.

## Header

One JSON line (`ibc_replay::Header`):

| Field | |
|---|---|
| `engine_version`, `ruleset_hash`, `seed`, `wasmtime_version`, `abi_version`, `result` | what was played and how it ended |
| `scenario`, `scenario_hash` | the scenario text `Game::new` was given (for the shooter, the `.ibcmap` text) and `Game::scenario_hash` of it |
| `bots` | team A, team B: `name`, `sha256`, `fuel_multiplier` (applied), `language` and `memory_multiplier` (applied) |
| `team_size` | units per team: unit ids `0..team_size` are team A, the next `team_size` team B. Lets anyone redact without the game |
| `redacted` | `[bool, bool]`: teams whose private data was removed |
| `rules` | `[{name, text}, ...]`: the texts the rules were parsed from, in order (`Rules::sources`; for the shooter `core`, `weapons`, `abilities` and `economy`, the `rules/*.toml` files). Omitted if the recorder could not vouch for them (rules changed in code after parsing) |

Re-simulation uses the header rules when present (they must hash to `ruleset_hash`), else the reader's
built-in rules (which must). So a replay stays verifiable and drawable after the built-in rules change, as
long as the engine version is the same. The viewer reads sizes and names from these rules too.

## Bytes

```text
"IBCR" | u32 LE format version (3) | raw DEFLATE(header JSON '\n' body)

body = varint tick_count, then per tick:
  varint event_count, events:
    0x00 Input     varint unit, varint len, bytes   (public)
    0x01 Input     varint unit, varint len, bytes   (private to the unit's team)
    0x02 Fault     varint unit
  u64 LE world hash
  for team A, then team B, unless the header marks it redacted:
    u64 LE memory hash
    varint record_count, records:
      0x00 Log   varint unit, varint len, bytes      (the unit's log output during this tick's turn)
      0x01 Fuel  varint unit, varint used, u8 0|1    (1: the turn ran out of fuel)
      0x02 Draw  varint unit, varint kind, zigzag x0, y0, x1, y1, varint color
```

Records of tick `t` were made by bots looking at frame `t` (the state before the step), so the viewer shows
them with that frame. Formats 1 and 2 are not read: their events were the shooter's actions and memory writes
in a layout of their own, and format 1 has one combined hash per tick, which cannot be split. Re-run the
match. The viewer reads the header line of every format to pick the engine build the replay names, so an older
replay still opens if the deployment ships that engine version's build; the format changed without an engine
version change, so a format-2 replay of the current engine version does not.

## Commands

```
ibc replay verify FILE                  # full or redacted; says which teams' memory was not checked
ibc replay redact IN OUT --keep A|B|none
ibc replay records FILE                 # private inputs (memory writes), logs, fuel and debug drawings as JSON
ibc replay info FILE                    # header
```

`ibc replay records` prints `{"redacted", "logs", "fuel", "draws", "mem"}`: per tick and unit, the logs, the
fuel and the drawings, and in `mem` the private inputs as the game describes them (`Game::recorded_json`; for
the shooter's memory writes `[tick, unit, scope, off, "hex bytes"]`).

## Match summary (`summary.json`)

Written next to the replay by `ibc run`, `ibc run-batch` and the worker (`ibc_replay::Summary`), so a finished
match can be counted without re-simulating it. Deterministic: no times, no paths. Fields are only added,
except that replay format 3 renamed `map_hash` to `scenario_hash`.

| Field | |
|---|---|
| `outcome`, `winner`, `score`, `ticks` | `"a"`, `"b"`, `"draw"` or `"unfinished"`; 0, 1 or null; rounds won; ticks simulated |
| `teams[i]` | team A, then team B: `name`, `wasm_sha256`, `fuel_multiplier`, `language`, `memory_multiplier`, `faults` (count) and `fuel` |
| `faults` | every bot crash: `{unit, team, tick, reason}` |
| `seed`, `engine_version`, `wasmtime_version`, `abi_version`, `ruleset_hash`, `scenario_hash` | what was played (`scenario_hash` is the header's: for the shooter, the map hash) |
| `final_state_hash`, `replay_sha256` | `Game::state_hash()` after the last tick (it covers the seed); SHA-256 of `replay.ibcr` |
| `game` | the game's statistics, `Game::summary_json()`; the shooter's are below |

`teams[i].fuel`: `total` used, `granted` (the sum of the turn budgets), `turns`, `out_of_fuel_turns`,
`max_per_tick` (all the team's units in one tick), `max_unit_turn` (one unit in one turn), and `turn_p50`,
`turn_p90`, `turn_p99`: nearest-rank percentiles of the fuel one unit used in one turn, over every turn the
team took.

`game`:

| Field | |
|---|---|
| `engine`, `ruleset_hash`, `map`, `map_hash`, `seed`, `winner`, `score`, `ticks`, `team_size`, `final_hash` | as above (`map_hash` is the summary's `scenario_hash`) |
| `rounds` | per finished round: `round`, `attackers` and `winner` (teams), `reason` (`ROUND_WIN_*`: elimination, detonation, defuse, clock), `ticks` (from its first buy tick to the tick that decided it), `planted` |
| `kills` | per `EVENT_KILL`, in order: `[tick, round, killer, victim, killer_team, victim_team, weapon]` |
| `units` | per unit: `id`, `team`, `kit`, `faulted`, `kills`, `deaths`, `damage`, `shots`, `plants`, `defuses` |
| `digest` | 16 hex digits: how the game went, without the seed |

A kill's `tick` is the tick being played when it was resolved (its event is in the next frame). The detonation
blast has `killer` and `killer_team` -1; `weapon` is -1 for an ability or the blast. Friendly kills are listed
too, while a unit's `kills` counts enemies only.

`digest` is FNV-1a over the ruleset and map hashes, `team_size`, the result, `ticks`, `rounds`, `kills` and
every unit's kit, fault flag and totals. It leaves out the seed, and `final_hash`, which covers it. The engine
draws nothing at random, so bots that ignore the seed play the same game under every seed, and those
games share one digest. `ibc-bench` counts games with the same map, slots and digest once.

Example, abridged (`rusher` against `holder` on `crossfire`, seed 1: 7 rounds, 46 kills):

```json
"fuel": {"total": 10159170, "granted": 330500000, "max_per_tick": 2000210, "max_unit_turn": 400042,
         "turns": 2630, "out_of_fuel_turns": 5, "turn_p50": 2128, "turn_p90": 2323, "turn_p99": 22707},
"game": {"digest": "2fb85c13b2a2fed1", "final_hash": "58facedd899908c4",
         "rounds": [{"round": 1, "attackers": 0, "winner": 0, "reason": 1, "ticks": 76, "planted": false}, ...],
         "kills": [[32, 1, 0, 9, 0, 1, 0], [39, 1, 1, 7, 0, 1, 0], ...], ...}
```

Rounds and kills are about 20 bytes a kill and 75 a round in the compact JSON the coordinator stores: a few
kilobytes for a match of a few dozen rounds and a hundred kills.

## Platform

The coordinator stores the full replay as the record and redacts on request:
`GET /v1/matches/{id}/replay?view=public|team|full`.

| View | Who | Private data kept |
|---|---|---|
| `public` (default) | anyone, no token | none |
| `team` | a team token of a team that played the match | that team's |
| `full` | the admin token | both (the stored bytes) |

A team token on `view=full`, a team that did not play, or the admin token on `view=team` get 403; no token on
`team` or `full` gets 401. A team that played both sides gets both sides' data on `view=team`. A stored file
that is not a format-3 replay cannot be redacted: `public` and `team` answer 410, `full` still serves it. The
last 32 redacted views are kept in memory, so a popular match is re-encoded once.

Workers never name bots, so the stored header names each side by a module hash prefix (docs/JOBS.md). The
`public` and `team` views replace both names with the current team names; `full` is the stored bytes, so it
keeps the prefixes and still hashes to `replay_sha256`.

Workers can read any blob, including full replays, by hash. That fits the existing trust model (workers run
both modules anyway) but means a worker token is as private as the admin token for replay privacy.
