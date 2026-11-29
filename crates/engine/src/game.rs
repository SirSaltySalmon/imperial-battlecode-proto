//! The shooter as an `ibc_game::Game`: what the platform's runner drives. The match loop is `Match`'s own
//! methods; the host calls are `ibc_abi::Host` behind the import table bots link against (`docs/ABI.md`).
//! Inputs are recorded in the encoding of `Input::into_recorded`, rules by the names of `SOURCES`.

use crate::{DebugDraw, Input, Map, Match, Ruleset, StateHashes};
use ibc_abi::{self as abi, Host as _};
use ibc_game::limits::Limits;
use ibc_game::wire::{put_varint, put_zigzag, Reader};
use ibc_game::{Guest, HostCall, RecordedInput};

/// The game this crate implements, for the platform.
pub type Entry = Match;

/// The names of the rules sources (`rules/<name>.toml`), in the order `Rules::sources` gives them.
const SOURCES: [&str; 4] = ["core", "weapons", "abilities", "economy"];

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

    fn sources(&self) -> Vec<(String, String)> {
        let s = &self.source;
        let texts = [&s.core, &s.weapons, &s.abilities, &s.economy];
        SOURCES
            .iter()
            .zip(texts)
            .map(|(name, text)| (name.to_string(), text.clone()))
            .collect()
    }

    /// Each of `SOURCES` exactly once, in any order, and nothing else.
    fn from_sources(sources: &[(&str, &str)]) -> Result<Ruleset, String> {
        let mut texts: [Option<&str>; 4] = [None; 4];
        for &(name, text) in sources {
            let i = SOURCES.iter().position(|n| *n == name).ok_or_else(|| {
                format!(
                    "unknown rules source {name:?} (the sources are {})",
                    SOURCES.join(", ")
                )
            })?;
            if texts[i].replace(text).is_some() {
                return Err(format!("rules source {name:?} is given twice"));
            }
        }
        let text =
            |i: usize| texts[i].ok_or_else(|| format!("rules source {:?} is missing", SOURCES[i]));
        Ruleset::from_toml(text(0)?, text(1)?, text(2)?, text(3)?)
    }
}

/// How a replay records the shooter's inputs. An action is public; a memory write is private to its team,
/// since memory never feeds the world (`docs/REPLAY.md`):
///
/// ```text
/// Act       0x00, varint kind, zigzag a, b, c
/// MemWrite  0x01, varint scope, varint off, then the bytes written (the rest of the input)
/// ```
impl Input {
    /// Only the team of the unit may see it.
    pub fn is_private(&self) -> bool {
        matches!(self, Input::MemWrite { .. })
    }

    pub fn into_recorded(self) -> RecordedInput {
        let mut data = Vec::new();
        let private = self.is_private();
        let unit = match self {
            Input::Act {
                unit,
                kind,
                a,
                b,
                c,
            } => {
                data.push(0);
                put_varint(&mut data, kind as u64);
                for v in [a, b, c] {
                    put_zigzag(&mut data, v);
                }
                unit
            }
            Input::MemWrite {
                unit,
                scope,
                off,
                data: bytes,
            } => {
                data.push(1);
                put_varint(&mut data, scope as u64);
                put_varint(&mut data, off as u64);
                data.extend_from_slice(&bytes);
                unit
            }
        };
        RecordedInput {
            unit,
            private,
            data,
        }
    }

    /// The input of `unit` that `into_recorded` encoded as `data`.
    pub fn decode(unit: u32, data: &[u8]) -> Result<Input, String> {
        let mut r = Reader::new(data);
        let input = match r.byte()? {
            0 => Input::Act {
                unit,
                kind: r.u32()?,
                a: r.zigzag()?,
                b: r.zigzag()?,
                c: r.zigzag()?,
            },
            1 => Input::MemWrite {
                unit,
                scope: r.u32()?,
                off: r.u32()?,
                data: r.rest().to_vec(),
            },
            t => return Err(format!("unknown input tag {t}")),
        };
        if !r.is_done() {
            return Err("trailing bytes after an action".into());
        }
        Ok(input)
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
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
    fn take_recorded(&mut self) -> Vec<RecordedInput> {
        Match::take_inputs(self)
            .into_iter()
            .map(Input::into_recorded)
            .collect()
    }
    /// `Match::apply_input`, checked: only accepted inputs are recorded, so a refusal means divergence.
    fn apply_recorded(&mut self, unit: u32, private: bool, data: &[u8]) -> Result<(), String> {
        let input = Input::decode(unit, data)?;
        if private != input.is_private() {
            let (what, marked) = match input {
                Input::Act { .. } => ("an action", "private"),
                Input::MemWrite { .. } => ("a memory write", "public"),
            };
            return Err(format!("{what} recorded as {marked}"));
        }
        let code = match input {
            Input::Act {
                unit,
                kind,
                a,
                b,
                c,
            } => self.apply_act(unit, kind, a, b, c),
            Input::MemWrite {
                unit,
                scope,
                off,
                data,
            } => self.apply_mem_write(unit, scope, off, &data),
        };
        match code {
            abi::OK => Ok(()),
            e => Err(format!(
                "refused with error {e} where it was recorded as accepted"
            )),
        }
    }
    /// An action is `[kind, a, b, c]`, a memory write `[scope, off, "hex bytes"]`.
    fn recorded_json(data: &[u8]) -> Result<String, String> {
        // The unit is not part of the description.
        let fields = match Input::decode(0, data)? {
            Input::Act { kind, a, b, c, .. } => serde_json::json!([kind, a, b, c]),
            Input::MemWrite {
                scope, off, data, ..
            } => serde_json::json!([scope, off, hex(&data)]),
        };
        Ok(fields.to_string())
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

/// The scenario as a map. A match given no scenario gets an empty one, and the shooter needs a map.
fn parse_map(text: &str) -> Result<Map, String> {
    if text.is_empty() {
        return Err("no map given: every match of this game is played on a map".into());
    }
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

    #[test]
    fn inputs_record_and_decode_back() {
        let act = Input::Act {
            unit: 3,
            kind: 9,
            a: i32::MIN,
            b: i32::MAX,
            c: -1,
        };
        let write = Input::MemWrite {
            unit: 7,
            scope: 1,
            off: 70000,
            data: vec![0, 255, 7],
        };
        for (input, private) in [(act, false), (write, true)] {
            let r = input.clone().into_recorded();
            assert_eq!((r.unit, r.private), (input_unit(&input), private));
            assert_eq!(Input::decode(r.unit, &r.data), Ok(input));
        }
        let empty = Input::MemWrite {
            unit: 0,
            scope: 2,
            off: 0,
            data: Vec::new(),
        };
        assert_eq!(
            Input::decode(0, &empty.clone().into_recorded().data),
            Ok(empty)
        );
        assert!(Input::decode(0, &[]).is_err());
        assert!(Input::decode(0, &[2]).unwrap_err().contains("tag 2"));
        assert!(
            Input::decode(0, &[0, 1, 2, 3]).is_err(),
            "an action cut short"
        );
        assert!(Input::decode(0, &[0, 1, 2, 3, 4, 5])
            .unwrap_err()
            .contains("trailing"));
    }

    fn input_unit(input: &Input) -> u32 {
        match input {
            Input::Act { unit, .. } | Input::MemWrite { unit, .. } => *unit,
        }
    }

    #[test]
    fn recorded_inputs_describe_themselves() {
        use ibc_game::Game;
        let act = Input::Act {
            unit: 1,
            kind: 2,
            a: -3,
            b: 4,
            c: 5,
        }
        .into_recorded();
        assert_eq!(Match::recorded_json(&act.data).unwrap(), "[2,-3,4,5]");
        let write = Input::MemWrite {
            unit: 1,
            scope: 0,
            off: 8,
            data: vec![0xab, 1],
        }
        .into_recorded();
        assert_eq!(
            Match::recorded_json(&write.data).unwrap(),
            r#"[0,8,"ab01"]"#
        );
        assert!(Match::recorded_json(&[9]).is_err());
    }

    #[test]
    fn a_match_without_a_map_is_refused_by_name() {
        use ibc_game::Game;
        let err = <Match as Game>::scenario_hash("").unwrap_err();
        assert!(err.starts_with("no map given"), "{err}");
        assert_eq!(
            <Match as Game>::new(Ruleset::builtin(), "", 1).err(),
            Some(err)
        );
        assert!(<Match as Game>::scenario_hash("name: x\n")
            .unwrap_err()
            .starts_with("map: "));
    }

    #[test]
    fn rules_rebuild_from_their_sources() {
        use ibc_game::Rules;
        let rules = Ruleset::builtin();
        let sources = rules.sources();
        assert_eq!(
            sources.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(),
            SOURCES
        );
        let mut named: Vec<(&str, &str)> = sources
            .iter()
            .map(|(n, t)| (n.as_str(), t.as_str()))
            .collect();
        named.reverse();
        assert_eq!(
            Ruleset::from_sources(&named).unwrap().hash(),
            rules.hash(),
            "any order"
        );
        assert!(Ruleset::from_sources(&named[1..])
            .unwrap_err()
            .contains("missing"));
        named.push(named[0]);
        assert!(Ruleset::from_sources(&named).unwrap_err().contains("twice"));
        named.pop();
        named.push(("maps", ""));
        assert!(Ruleset::from_sources(&named)
            .unwrap_err()
            .contains("unknown"));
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
