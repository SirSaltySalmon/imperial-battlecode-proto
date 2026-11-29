//! The shooter as an `ibc_game::Game`: what the platform's runner drives. The match loop is `Match`'s own
//! methods; the host calls are `ibc_abi::Host` behind the import table bots link against (`docs/ABI.md`).

use crate::{DebugDraw, Input, Map, Match, Ruleset, StateHashes};
use ibc_abi::{self as abi, Host as _};
use ibc_game::limits::Limits;
use ibc_game::{Guest, HostCall};

/// The game this crate implements, for the platform.
pub type Entry = Match;

impl ibc_game::Rules for Ruleset {
    fn builtin() -> Ruleset {
        Ruleset::builtin()
    }

    fn hash(&self) -> u64 {
        Ruleset::hash(self)
    }

    fn limits(&self) -> Limits {
        Limits {
            languages: self.languages.clone(),
            memory_bytes: self.memory_bytes,
            stack_limit: self.stack_limit as u32,
        }
    }
}

impl ibc_game::Game for Match {
    const ENGINE_VERSION: &'static str = crate::ENGINE_VERSION;
    const ABI_VERSION: u32 = abi::ABI_VERSION;
    const IMPORT_MODULE: &'static str = abi::IMPORT_MODULE;
    const OK: i32 = abi::OK;
    const ERR_BAD_PTR: i32 = abi::ERR_BAD_PTR;
    const FUEL_IOV: u64 = abi::FUEL_IOV;
    const FUEL_RANDOM: u64 = abi::FUEL_RANDOM;

    type Rules = Ruleset;
    type Input = Input;

    fn scenario_hash(text: &str) -> Result<u64, String> {
        Ok(parse_map(text)?.hash())
    }

    fn new(rules: Ruleset, scenario: &str, seed: u64) -> Result<Match, String> {
        Ok(Match::new(rules, parse_map(scenario)?, seed))
    }

    fn host_calls() -> &'static [HostCall<Match>] {
        &HOST_CALLS
    }

    fn unit_count(&self) -> u32 {
        Match::unit_count(self)
    }
    fn unit_team(&self, unit: u32) -> i32 {
        Match::unit_team(self, unit)
    }
    fn turn_order(&self) -> Vec<u32> {
        Match::turn_order(self)
    }
    fn fuel_budget(&self, unit: u32) -> u64 {
        Match::fuel_budget(self, unit)
    }
    fn tick(&self) -> u32 {
        Match::tick(self)
    }
    fn step(&mut self) {
        Match::step(self)
    }
    fn finished(&self) -> bool {
        Match::finished(self)
    }
    fn winner(&self) -> Option<i32> {
        Match::winner(self)
    }
    fn score(&self) -> [i32; 2] {
        Match::score(self)
    }
    fn state_hash(&self) -> u64 {
        Match::state_hash(self)
    }
    fn state_hashes(&self) -> StateHashes {
        Match::state_hashes(self)
    }
    fn take_inputs(&mut self) -> Vec<Input> {
        Match::take_inputs(self)
    }
    fn apply_input(&mut self, input: &Input) {
        Match::apply_input(self, input)
    }
    fn fault(&mut self, unit: u32) {
        Match::fault(self, unit)
    }
    fn take_debug(&mut self) -> Vec<DebugDraw> {
        Match::take_debug(self)
    }
    fn frame_json(&self) -> String {
        Match::frame_json(self)
    }
    fn summary_json(&self) -> String {
        Match::summary_json(self)
    }
}

fn parse_map(text: &str) -> Result<Map, String> {
    Map::parse(text).map_err(|e| format!("map: {e}"))
}

/// The shooter's imports of module `ibc` (`docs/ABI.md`). The platform adds `end_turn`, `fuel_remaining` and
/// `log`.
static HOST_CALLS: [HostCall<Match>; 8] = [
    HostCall {
        name: "count",
        arity: 1,
        fuel: abi::FUEL_COUNT,
        handler: count,
    },
    HostCall {
        name: "get",
        arity: 4,
        fuel: abi::FUEL_GET,
        handler: get,
    },
    HostCall {
        name: "act",
        arity: 4,
        fuel: abi::FUEL_ACT,
        handler: act,
    },
    HostCall {
        name: "los",
        arity: 4,
        fuel: abi::FUEL_LOS,
        handler: los,
    },
    HostCall {
        name: "raycast",
        arity: 4,
        fuel: abi::FUEL_RAYCAST,
        handler: raycast,
    },
    HostCall {
        name: "mem_read",
        arity: 4,
        fuel: abi::FUEL_MEM,
        handler: mem_read,
    },
    HostCall {
        name: "mem_write",
        arity: 4,
        fuel: abi::FUEL_MEM,
        handler: mem_write,
    },
    HostCall {
        name: "debug_draw",
        arity: 6,
        fuel: abi::FUEL_DEBUG,
        handler: debug_draw,
    },
];

fn count(m: &mut Match, unit: u32, a: &[i32], _: &mut Guest<'_>) -> i32 {
    m.count(unit, a[0] as u32)
}

/// The engine writes the row into the scratch buffer, then as much of it as fits goes to `out`.
fn get(m: &mut Match, unit: u32, a: &[i32], guest: &mut Guest<'_>) -> i32 {
    let (table, index, out, cap) = (a[0] as u32, a[1] as u32, a[2] as u32, a[3] as u32);
    let row = &mut *guest.scratch;
    let r = m.get(unit, table, index, row);
    if r < 0 {
        return r;
    }
    // Records only grow at the end, so a bot built against a shorter record gets the prefix it knows.
    // A map row has no such prefix: it must fit.
    if row.len() > cap as usize && table == abi::T_MAP_ROW {
        return -abi::ERR_BUFFER_TOO_SMALL;
    }
    let n = row.len().min(cap as usize);
    if !guest.memory.write(out, &row[..n]) {
        return -abi::ERR_BAD_PTR;
    }
    n as i32
}

fn act(m: &mut Match, unit: u32, a: &[i32], _: &mut Guest<'_>) -> i32 {
    m.act(unit, a[0] as u32, a[1], a[2], a[3])
}

fn los(m: &mut Match, _unit: u32, a: &[i32], _: &mut Guest<'_>) -> i32 {
    m.los(a[0], a[1], a[2], a[3])
}

fn raycast(m: &mut Match, _unit: u32, a: &[i32], _: &mut Guest<'_>) -> i32 {
    m.raycast(a[0], a[1], a[2], a[3])
}

/// The engine checks the request first and lends the bytes, which are copied straight into guest memory.
/// Nothing the size of `len` is allocated, so a refused read costs what its fuel says.
fn mem_read(m: &mut Match, unit: u32, a: &[i32], guest: &mut Guest<'_>) -> i32 {
    let (scope, off, ptr, len) = (a[0] as u32, a[1] as u32, a[2] as u32, a[3] as u32);
    let src = match m.mem_view(unit, scope, off, len as usize) {
        Ok(src) => src,
        Err(e) => return e,
    };
    match guest.memory.get_mut(ptr, len) {
        Some(dst) => {
            dst.copy_from_slice(src);
            abi::OK
        }
        None => abi::ERR_BAD_PTR,
    }
}

/// Hands the engine the guest's bytes in place.
fn mem_write(m: &mut Match, unit: u32, a: &[i32], guest: &mut Guest<'_>) -> i32 {
    let (scope, off, ptr, len) = (a[0] as u32, a[1] as u32, a[2] as u32, a[3] as u32);
    let Some(src) = guest.memory.get(ptr, len) else {
        return abi::ERR_BAD_PTR;
    };
    m.mem_write(unit, scope, off, src)
}

fn debug_draw(m: &mut Match, unit: u32, a: &[i32], _: &mut Guest<'_>) -> i32 {
    m.debug_draw(unit, a[0] as u32, a[1], a[2], a[3], a[4], a[5] as u32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ibc_game::GameInfo;

    #[test]
    fn the_imports_are_the_frozen_abi() {
        let info = GameInfo::of::<Match>(&Ruleset::builtin());
        let abi = [
            "end_turn",
            "fuel_remaining",
            "count",
            "get",
            "act",
            "los",
            "raycast",
            "mem_read",
            "mem_write",
            "debug_draw",
            "log",
        ];
        assert_eq!(info.imports, abi);
        assert_eq!((info.import_module, info.abi_version), ("ibc", 1));
        let rules = Ruleset::builtin();
        assert_eq!(
            (info.limits.memory_bytes, info.limits.stack_limit),
            (rules.memory_bytes, rules.stack_limit as u32)
        );
        assert_eq!(info.limits.languages, rules.languages);
    }

    /// The runner passes each handler exactly `arity` arguments; a handler that reads more would panic.
    #[test]
    fn every_handler_reads_only_its_arguments() {
        let map = Map::parse(include_str!("../../../maps/crossfire.ibcmap")).unwrap();
        let mut m = Match::new(Ruleset::builtin(), map, 1);
        let (mut bytes, mut scratch) = (vec![0u8; 1 << 16], Vec::new());
        for call in &HOST_CALLS {
            let mut guest = Guest {
                memory: ibc_game::GuestMemory::new(Some(&mut bytes)),
                scratch: &mut scratch,
            };
            (call.handler)(&mut m, 0, &vec![0; call.arity], &mut guest);
            scratch.clear();
        }
    }
}
