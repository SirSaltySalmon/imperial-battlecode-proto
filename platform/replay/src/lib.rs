//! Replay container, match summary and verification, for any `ibc_game::Game`.
//!
//! A replay holds everything needed to re-simulate a match without the bots: the scenario text, the rules,
//! the seed and every input the game accepted, in order. The container never reads an input: each is the
//! game's own bytes under the unit that made it, marked private if only that unit's team may see it.
//! `verify::<G>` re-runs a replay on game `G` and compares every state hash. Next to the inputs it carries
//! per-team records that never feed a hash (logs, per-turn fuel, debug drawings). A team's private inputs and
//! records are private to that team: `Replay::redact` removes them and the result still verifies, because
//! the per-tick hash is split into a world hash and one memory hash per team. The byte format is in `codec`
//! and docs/REPLAY.md.
//!
//! Nothing here touches the filesystem, so the crate also builds for `wasm32-unknown-unknown` (the viewer).

mod codec;
mod language;
mod records;
mod redact;
mod summary;

pub use ibc_game::{DebugDraw, Game, RecordedInput, Rules, StateHashes};
pub use language::{detect_languages, LANGUAGE_SECTION};
pub use records::records_json;
pub use redact::Keep;
pub use summary::{Fault, Summary, TeamFuel, TeamSummary};

use serde::{Deserialize, Serialize};

pub const MAGIC: &[u8; 4] = b"IBCR";
pub const FORMAT_VERSION: u32 = 3;

/// Lower-case hex SHA-256 of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest;
    let d = sha2::Sha256::digest(bytes);
    let mut s = String::with_capacity(64);
    for b in d {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

/// 64-bit hashes are written as 16 hex digits so JSON consumers never lose precision.
pub fn hash_hex(h: u64) -> String {
    format!("{h:016x}")
}

pub fn parse_hash_hex(s: &str) -> Result<u64, String> {
    u64::from_str_radix(s, 16).map_err(|e| format!("bad hash {s:?}: {e}"))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BotInfo {
    pub name: String,
    /// SHA-256 of the wasm module of this team, hex.
    pub sha256: String,
    /// Fuel multiplier applied to the game's per-tick budget: the language's row of the rules, unless the run
    /// overrode it.
    pub fuel_multiplier: f64,
    /// The bot's language, as the runner resolved it ("" for bots that are not modules, e.g. a native run).
    pub language: String,
    /// Multiplier applied to the rules' `memory_bytes` for this team's units.
    pub memory_multiplier: f64,
}

/// How the match ended. Stored in the header so a replay can be checked against it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchResult {
    /// 0 = team A, 1 = team B, null = draw or unfinished.
    pub winner: Option<i32>,
    pub score: [i32; 2],
    /// Ticks simulated.
    pub ticks: u32,
    /// False if the run stopped at a `max_ticks` cap before the engine ended the match.
    pub finished: bool,
}

/// One text the rules were parsed from (`Rules::sources`; for the shooter, `rules/<name>.toml`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleSource {
    pub name: String,
    pub text: String,
}

/// The rules the match was played under, as the named texts they were parsed from, in order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct HeaderRules(pub Vec<RuleSource>);

impl HeaderRules {
    /// The sources of `rules`, if they still rebuild `rules` (rules changed after parsing do not).
    pub fn of<R: Rules>(rules: &R) -> Option<HeaderRules> {
        let sources = rules.sources().into_iter().map(|(name, text)| RuleSource { name, text }).collect();
        let sources = HeaderRules(sources);
        let same = sources.parse::<R>().is_ok_and(|r| r.hash() == rules.hash());
        same.then_some(sources)
    }

    pub fn parse<R: Rules>(&self) -> Result<R, String> {
        let named: Vec<(&str, &str)> = self.0.iter().map(|s| (s.name.as_str(), s.text.as_str())).collect();
        R::from_sources(&named)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Header {
    pub engine_version: String,
    /// Hex, see `hash_hex`.
    pub ruleset_hash: String,
    /// Hex: `Game::scenario_hash` of `scenario`.
    pub scenario_hash: String,
    /// The text of the scenario the match was played in (`Game::new`; for the shooter, the map).
    pub scenario: String,
    pub seed: u64,
    /// Wasmtime version that executed the bots ("" if none, e.g. a native simulation).
    pub wasmtime_version: String,
    pub abi_version: u32,
    /// Team A, team B.
    pub bots: [BotInfo; 2],
    pub result: MatchResult,
    /// Units per team: unit ids `0..team_size` are team A, the next `team_size` team B. Lets a replay be
    /// redacted without the game that recorded it.
    pub team_size: u32,
    /// Teams whose private inputs, memory hashes and records were removed (`Replay::redact`).
    pub redacted: [bool; 2],
    /// The rules of the match. `None` if the recorder ran rules it had no source for; readers then use their
    /// built-in rules, which must hash to `ruleset_hash`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rules: Option<HeaderRules>,
}

impl Header {
    /// Team (0 or 1) of a unit id, by the platform's numbering (`team_size`).
    pub fn unit_team(&self, unit: u32) -> usize {
        (unit >= self.team_size) as usize
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// An input the game accepted from `unit`'s bot (`RecordedInput`). `data` is the game's encoding, which
    /// this crate never reads; a `private` input is removed with its unit's team's private data.
    Input { unit: u32, private: bool, data: Vec<u8> },
    /// The bot of this unit crashed; the game was told with `Game::fault`.
    Fault(u32),
}

/// What a team's bots produced that is not a simulation input. Never part of any hash.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Record {
    /// Bytes the unit wrote to its log (`ibc.log`, stdout, stderr) during its turn this tick.
    Log { unit: u32, text: Vec<u8> },
    /// Fuel the unit used in its turn this tick; `out_of_fuel` if the budget ran out before `end_turn`.
    Fuel { unit: u32, used: u64, out_of_fuel: bool },
    /// A `debug_draw` call made this tick.
    Draw(DebugDraw),
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct TickRecord {
    pub events: Vec<Event>,
    /// `Game::state_hashes()` after the step. The memory hash of a redacted team is 0.
    pub hashes: StateHashes,
    /// Records of team A and team B, in the order they happened. Empty for a redacted team.
    pub private: [Vec<Record>; 2],
}

impl TickRecord {
    /// `Game::state_hash()` after the step. Meaningless on a redacted replay.
    pub fn state_hash(&self) -> u64 {
        self.hashes.combined()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Replay {
    pub header: Header,
    pub ticks: Vec<TickRecord>,
}

/// Builds a replay tick by tick while a match runs.
pub struct ReplayWriter {
    header: Header,
    ticks: Vec<TickRecord>,
    current: TickRecord,
}

impl ReplayWriter {
    /// `header.result` is a placeholder until `finish`.
    pub fn new(header: Header) -> ReplayWriter {
        ReplayWriter { header, ticks: Vec::new(), current: TickRecord::default() }
    }

    /// What the game accepted since the last call (`Game::take_recorded`), in order.
    pub fn inputs(&mut self, inputs: Vec<RecordedInput>) {
        let events = inputs.into_iter().map(|i| Event::Input { unit: i.unit, private: i.private, data: i.data });
        self.current.events.extend(events);
    }

    pub fn fault(&mut self, unit: u32) {
        self.current.events.push(Event::Fault(unit));
    }

    /// A non-simulation record of the current tick for `team`.
    pub fn record(&mut self, team: usize, record: Record) {
        self.current.private[team & 1].push(record);
    }

    /// Debug drawings of the current tick (`Game::take_debug`), filed under each unit's team.
    pub fn draws(&mut self, draws: Vec<DebugDraw>) {
        for d in draws {
            let team = self.header.unit_team(d.0);
            self.record(team, Record::Draw(d));
        }
    }

    /// Close the current tick with the post-step state hashes.
    pub fn end_tick(&mut self, hashes: StateHashes) {
        let mut tick = std::mem::take(&mut self.current);
        tick.hashes = hashes;
        self.ticks.push(tick);
    }

    pub fn ticks(&self) -> u32 {
        self.ticks.len() as u32
    }

    pub fn finish(mut self, result: MatchResult) -> Replay {
        self.header.result = result;
        Replay { header: self.header, ticks: self.ticks }
    }
}

impl Replay {
    /// The rules to re-simulate with: the header's own rules if present, else the built-in rules of this
    /// build of the game. Either must hash to the header's `ruleset_hash`.
    pub fn rules<R: Rules>(&self) -> Result<R, String> {
        let want = &self.header.ruleset_hash;
        let (rules, whose) = match &self.header.rules {
            Some(r) => {
                let rules = r.parse::<R>().map_err(|e| format!("replay header rules do not parse: {e}"))?;
                (rules, "header rules")
            }
            None => (R::builtin(), "this build"),
        };
        let got = hash_hex(rules.hash());
        if &got != want {
            return Err(format!("ruleset mismatch: replay has {want}, {whose} hash to {got}"));
        }
        Ok(rules)
    }

    /// A fresh game in the initial state of the replay. Fails if the engine version, rules or scenario of
    /// this build of `G` do not reproduce the recorded identity.
    pub fn new_game<G: Game>(&self) -> Result<G, String> {
        let h = &self.header;
        if h.engine_version != G::ENGINE_VERSION {
            return Err(format!(
                "replay was recorded with engine {} but this build is {}",
                h.engine_version,
                G::ENGINE_VERSION
            ));
        }
        let rules = self.rules::<G::Rules>()?;
        let hash = G::scenario_hash(&h.scenario).map_err(|e| format!("replay scenario does not parse: {e}"))?;
        let hash = hash_hex(hash);
        if hash != h.scenario_hash {
            return Err(format!("scenario hash mismatch: header {}, parsed {hash}", h.scenario_hash));
        }
        G::new(rules, &h.scenario, h.seed)
    }

    /// Re-simulate on `G`, calling `on_frame` with the game before the first tick and after every step.
    /// Stops with an error at the first input `G` does not re-apply (`Game::apply_recorded`) and at the first
    /// hash that differs: the world hash on every tick, and the memory hash of each team that is not redacted.
    pub fn simulate<G: Game>(&self, mut on_frame: impl FnMut(&G)) -> Result<G, String> {
        let mut g = self.new_game::<G>()?;
        on_frame(&g);
        for (i, t) in self.ticks.iter().enumerate() {
            for e in &t.events {
                match e {
                    Event::Input { unit, private, data } => g
                        .apply_recorded(*unit, *private, data)
                        .map_err(|e| format!("input of unit {unit} in tick {i} does not re-apply: {e}"))?,
                    Event::Fault(unit) => g.fault(*unit),
                }
            }
            g.step();
            self.check_tick(i, t, &g.state_hashes())?;
            on_frame(&g);
        }
        Ok(g)
    }

    /// Compare re-simulated hashes after tick `i` with the record: the world hash, and the memory hash of each
    /// team that is not redacted.
    pub fn check_tick(&self, i: usize, t: &TickRecord, got: &StateHashes) -> Result<(), String> {
        if got.world != t.hashes.world {
            return Err(format!(
                "state hash mismatch after tick {i}: replay {}, re-simulated {}",
                hash_hex(t.hashes.world),
                hash_hex(got.world)
            ));
        }
        for team in 0..2 {
            if !self.header.redacted[team] && got.memory[team] != t.hashes.memory[team] {
                return Err(format!(
                    "team {} memory hash mismatch after tick {i}: replay {}, re-simulated {}",
                    ["A", "B"][team],
                    hash_hex(t.hashes.memory[team]),
                    hash_hex(got.memory[team])
                ));
            }
        }
        Ok(())
    }
}

/// Re-simulate the replay on `G` and compare every per-tick hash and the final result.
pub fn verify<G: Game>(replay: &Replay) -> Result<(), String> {
    let m = replay.simulate::<G>(|_| {})?;
    let r = &replay.header.result;
    if r.ticks as usize != replay.ticks.len() {
        return Err(format!("header says {} ticks but the body has {}", r.ticks, replay.ticks.len()));
    }
    if m.score() != r.score {
        return Err(format!("final score mismatch: replay {:?}, re-simulated {:?}", r.score, m.score()));
    }
    if m.winner() != r.winner {
        return Err(format!("winner mismatch: replay {:?}, re-simulated {:?}", r.winner, m.winner()));
    }
    if m.finished() != r.finished {
        return Err(format!("finished flag mismatch: replay {}, re-simulated {}", r.finished, m.finished()));
    }
    Ok(())
}
