//! The seam between the platform (runner, replays, coordinator) and the simulation it plays: a deterministic
//! two-team game that bots play through wasm imports. The simulation implements `Game` (one game, that is one
//! match, `docs/GLOSSARY.md`), and the platform drives any `Game` the same way. Nothing here knows wasmtime
//! or a particular simulation.

pub mod limits;
pub mod wire;

use limits::Limits;
use std::ops::Range;

/// The imports the platform itself provides in the import module, whatever the game's table says:
/// `end_turn()` ends the bot's turn, `fuel_remaining() -> i64` reads what is left of it, and
/// `log(ptr, len) -> i32` appends to the unit's log (`Game::OK`, or `Game::ERR_BAD_PTR`).
pub const END_TURN: &str = "end_turn";
pub const FUEL_REMAINING: &str = "fuel_remaining";
pub const LOG: &str = "log";

/// The rules a game is played under: every tunable number, as data.
pub trait Rules: Sized {
    /// The rules compiled into this build.
    fn builtin() -> Self;
    /// Hash of every number that affects simulation. Part of a match's identity.
    fn hash(&self) -> u64;
    /// What each bot may use.
    fn limits(&self) -> Limits;
    /// The texts these rules were parsed from, as (name, text) in a fixed order: what a replay carries so it
    /// can be re-simulated under the rules it was played under. Rules changed after parsing still return
    /// their old texts; a recorder keeps them only if `from_sources` rebuilds rules of the same `hash()`.
    fn sources(&self) -> Vec<(String, String)>;
    /// Rules parsed from what `sources()` returned, or why these sources are not rules.
    fn from_sources(sources: &[(&str, &str)]) -> Result<Self, String>;
}

/// An input as a replay records it (`Game::take_recorded`): the unit whose bot made it, whether only that
/// unit's team may see it, and the game's own encoding of it. The platform stores, orders and redacts
/// inputs by `unit` and `private` alone and never reads `data`; the game reads it back
/// (`Game::apply_recorded`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordedInput {
    pub unit: u32,
    /// Only the unit's team may see this input. A replay redacted for the other team leaves it out, so a
    /// private input may change the team's memory hash (`StateHashes::memory`) and nothing else.
    pub private: bool,
    pub data: Vec<u8>,
}

/// One game (a match), as the platform drives it. A game is a pure function of (engine version, rules,
/// scenario, bots, seed).
///
/// Every tick the runner reads `turn_order()` once, before any bot runs. Each unit in it then takes its turn:
/// its bot calls the game's `host_calls()` (and the platform's imports). A unit whose bot crashes is
/// `fault`ed right there, after `take_recorded()` has taken what the game accepted so far, so a replay keeps
/// the inputs ahead of the fault exactly as they happened. After the last turn the runner takes the inputs
/// (`take_recorded()`, again before `step()`) and the debug drawings, then calls `step()`. It stops once
/// the match is `finished()`. Re-simulating a replay is the same loop with `apply_recorded()` in place of
/// the bots, in recorded order: inputs and faults as they came, then `step()`.
pub trait Game: Sized + Send + 'static {
    /// Version of the simulation. Part of a match's identity.
    const ENGINE_VERSION: &'static str;
    /// Version of what bots see.
    const ABI_VERSION: u32;
    /// The wasm module bots import every host call from, the platform's included.
    const IMPORT_MODULE: &'static str;
    /// What the platform's `log` returns when it appended, and when the bytes are not in guest memory.
    const OK: i32;
    const ERR_BAD_PTR: i32;
    /// Fuel per iovec of a WASI `fd_write`, and per 8 bytes (rounded up) of a WASI `random_get`.
    const FUEL_IOV: u64;
    const FUEL_RANDOM: u64;

    type Rules: Rules;

    /// Hash of a scenario, or why the text is not one. A scenario is hashed from its parsed content, not
    /// its bytes.
    fn scenario_hash(text: &str) -> Result<u64, String>;
    /// A game under `rules` in `scenario` (for the shooter, a map), seeded with `seed`.
    fn new(rules: Self::Rules, scenario: &str, seed: u64) -> Result<Self, String>;
    /// The wasm imports of the simulation, beside the platform's (`import_names`).
    fn host_calls() -> &'static [HostCall<Self>];

    /// An even number: two teams of `unit_count() / 2` units each.
    fn unit_count(&self) -> u32;
    /// The team of a unit: 0 for the first half of the ids, 1 for the second (a replay files private data by
    /// that numbering, `ibc_replay::Header::team_size`, and the runner refuses a game that numbers otherwise).
    fn unit_team(&self, unit: u32) -> i32;
    /// The units whose bots run this tick, in order.
    fn turn_order(&self) -> Vec<u32>;
    /// Fuel for this unit this tick, before any per-language multiplier.
    fn fuel_budget(&self, unit: u32) -> u64;
    fn tick(&self) -> u32;
    fn step(&mut self);
    fn finished(&self) -> bool;
    fn winner(&self) -> Option<i32>;
    fn score(&self) -> [i32; 2];
    fn state_hash(&self) -> u64;
    fn state_hashes(&self) -> StateHashes;
    /// What a bot did that the simulation depends on, since the last call, in the order a replay must
    /// re-apply it: every input the game accepted, and nothing it refused. Call before `fault()` and before
    /// `step()`.
    fn take_recorded(&mut self) -> Vec<RecordedInput>;
    /// Replay path: re-apply an input of `unit` that `take_recorded` returned. Nothing is recorded again.
    /// An error if it is not an input this game would have recorded here: `data` does not decode, `private`
    /// is not what the game records for such an input, or the game refuses it in this state (only accepted
    /// inputs are recorded, so the replay and this build diverged).
    fn apply_recorded(&mut self, unit: u32, private: bool, data: &[u8]) -> Result<(), String>;
    /// A recorded input's `data` as a JSON array of its fields, for tools that list inputs (`ibc replay
    /// records` lists the private ones after their tick and unit). An error if it is not an input of this
    /// game.
    fn recorded_json(data: &[u8]) -> Result<String, String>;
    /// The bot of this unit crashed: it idles for the rest of the match.
    fn fault(&mut self, unit: u32);
    /// Debug drawings made since the last call. Call before `step()` to record them.
    fn take_debug(&mut self) -> Vec<DebugDraw>;
    /// Full, unfogged state of the current tick as one JSON object (viewers and analysis tools).
    fn frame_json(&self) -> String;
    /// End-of-match statistics as JSON.
    fn summary_json(&self) -> String;
}

/// One wasm import of the simulation: `name` in `Game::IMPORT_MODULE`, `arity` i32 parameters, one i32
/// result. The runner charges `fuel` before it calls `handler` (`docs/ABI.md`, Fuel), so the fee is paid
/// before the arguments are checked.
pub struct HostCall<G> {
    pub name: &'static str,
    pub arity: usize,
    pub fuel: u64,
    /// Gets the game, the calling unit, exactly `arity` arguments and the caller's memory. A handler that
    /// reads past `arity` arguments panics the runner, so a game tests its table (the shooter's does).
    pub handler: fn(&mut G, u32, &[i32], &mut Guest<'_>) -> i32,
}

/// Every import of `Game::IMPORT_MODULE` a bot may use: the platform's and the game's.
pub fn import_names<G: Game>() -> Vec<&'static str> {
    let mut names = vec![END_TURN, FUEL_REMAINING];
    names.extend(G::host_calls().iter().map(|c| c.name));
    names.push(LOG);
    names
}

/// What a host call reaches of the bot that made it.
pub struct Guest<'a> {
    /// The bot's linear memory.
    pub memory: GuestMemory<'a>,
    /// Bytes the platform keeps per unit, so that a call can stage a result without allocating. Empty when a
    /// call begins; its capacity is what earlier calls left.
    pub scratch: &'a mut Vec<u8>,
}

/// A bot's linear memory. Every access is bounds-checked: a range that is not all inside it is `None`.
pub struct GuestMemory<'a>(Option<&'a mut [u8]>);

impl<'a> GuestMemory<'a> {
    /// `None` for a module without a memory, where every access fails.
    pub fn new(bytes: Option<&'a mut [u8]>) -> GuestMemory<'a> {
        GuestMemory(bytes)
    }

    fn span(&self, ptr: u32, len: u32) -> Option<Range<usize>> {
        let start = ptr as usize;
        let end = start.checked_add(len as usize)?;
        (end <= self.0.as_ref()?.len()).then_some(start..end)
    }

    pub fn get(&self, ptr: u32, len: u32) -> Option<&[u8]> {
        let r = self.span(ptr, len)?;
        Some(&self.0.as_ref()?[r])
    }

    pub fn get_mut(&mut self, ptr: u32, len: u32) -> Option<&mut [u8]> {
        let r = self.span(ptr, len)?;
        Some(&mut self.0.as_mut()?[r])
    }

    /// Copy `bytes` to `ptr`. False, and nothing written, if they do not fit.
    pub fn write(&mut self, ptr: u32, bytes: &[u8]) -> bool {
        match self.get_mut(ptr, bytes.len() as u32) {
            Some(dst) => {
                dst.copy_from_slice(bytes);
                true
            }
            None => false,
        }
    }
}

/// What the platform needs to know of a game outside a match (the upload check, the API), as plain data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GameInfo {
    pub limits: Limits,
    pub import_module: &'static str,
    /// Every import of `import_module` a bot may use (`import_names`).
    pub imports: Vec<&'static str>,
    pub abi_version: u32,
    pub engine_version: &'static str,
}

impl GameInfo {
    pub fn of<G: Game>(rules: &G::Rules) -> GameInfo {
        GameInfo {
            limits: rules.limits(),
            import_module: G::IMPORT_MODULE,
            imports: import_names::<G>(),
            abi_version: G::ABI_VERSION,
            engine_version: G::ENGINE_VERSION,
        }
    }
}

/// FNV-1a 64. Used for state, scenario and rules hashes.
pub struct Fnv(u64);

impl Fnv {
    pub fn new() -> Fnv {
        Fnv(0xcbf29ce484222325)
    }
    pub fn bytes(&mut self, b: &[u8]) {
        for &x in b {
            self.0 = (self.0 ^ x as u64).wrapping_mul(0x100000001b3);
        }
        // length suffix so adjacent fields cannot run together
        self.0 = (self.0 ^ b.len() as u64).wrapping_mul(0x100000001b3);
    }
    pub fn i32(&mut self, v: i32) {
        for x in v.to_le_bytes() {
            self.0 = (self.0 ^ x as u64).wrapping_mul(0x100000001b3);
        }
    }
    pub fn u64(&mut self, v: u64) {
        for x in v.to_le_bytes() {
            self.0 = (self.0 ^ x as u64).wrapping_mul(0x100000001b3);
        }
    }
    pub fn finish(&self) -> u64 {
        self.0
    }
}

impl Default for Fnv {
    fn default() -> Self {
        Fnv::new()
    }
}

/// The per-tick state hash, split so that a replay can leave out one team's private inputs and still verify:
/// `world` covers everything no private input can change, `memory[t]` what team `t`'s private inputs can
/// (for the shooter, the team's team, draft and buy memory).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StateHashes {
    pub world: u64,
    pub memory: [u64; 2],
}

impl StateHashes {
    /// One number for the whole state (summaries, goldens).
    pub fn combined(&self) -> u64 {
        let mut h = Fnv::new();
        h.u64(self.world);
        h.u64(self.memory[0]);
        h.u64(self.memory[1]);
        h.finish()
    }
}

/// One `debug_draw` call: (unit, kind, x0, y0, x1, y1, color). Never part of the state hash.
pub type DebugDraw = (u32, u32, i32, i32, i32, i32, u32);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guest_memory_is_bounds_checked() {
        let mut bytes = [0u8; 8];
        let mut m = GuestMemory::new(Some(&mut bytes));
        assert!(m.write(4, &[1, 2, 3, 4]));
        assert_eq!(m.get(3, 2), Some(&[0, 1][..]));
        assert!(!m.write(5, &[9; 4]), "past the end");
        assert_eq!(m.get(u32::MAX, 2), None, "overflow");
        assert_eq!(m.get(8, 0), Some(&[][..]));
        let mut none = GuestMemory::new(None);
        assert!(none.get(0, 0).is_none() && !none.write(0, &[]));
    }
}
