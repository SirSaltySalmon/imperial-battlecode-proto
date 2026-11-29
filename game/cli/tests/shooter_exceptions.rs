//! Wasm exception handling with the shooter: the modules the coordinator's upload check is tested with
//! (fixtures/exceptions, crates/coordinator/src/wasmcheck.rs) are the ones the runner runs, so the two agree
//! on what a bot may use. A bot that throws and catches keeps playing and moving; the legacy encoding is
//! refused. Moved from `ibc-runner`'s tests, which play a test game now (`ibc-testgame`) with copies of these
//! modules; the shooter is tested here, where it meets the platform.

use ibc_engine::{Match, Ruleset};
use ibc_replay::Record;
use ibc_runner::{run_match, BotSpec, MatchConfig, MatchOutput};

const MAP: &str = include_str!("../../../maps/crossfire.ibcmap");
const TICKS: u32 = 40;

/// Throws and catches across calls every turn (see the file). The coordinator's upload check accepts the
/// same module (crates/coordinator/src/wasmcheck.rs).
const THROWER: &str = include_str!("../../../fixtures/exceptions/thrower.wat");
/// The legacy `try`/`catch` encoding, refused here and by the coordinator.
const LEGACY: &str = include_str!("../../../fixtures/exceptions/legacy.wat");

const IDLE: &str = r#"(module
  (import "ibc" "end_turn" (func $end_turn))
  (memory (export "memory") 1)
  (func (export "_start") (loop $l (call $end_turn) (br $l))))"#;

fn bot(name: &str, wat: &str) -> BotSpec {
    BotSpec::new(name, wat::parse_str(wat).unwrap())
}

fn run(a: BotSpec, b: BotSpec) -> MatchOutput {
    run_match::<Match>(MatchConfig {
        rules: Ruleset::builtin(),
        scenario: MAP.into(),
        seed: 42,
        bots: [a, b],
        log_limit: 8 << 20,
        max_ticks: Some(TICKS),
        frames: false,
    })
    .unwrap()
}

fn team_a(out: &MatchOutput) -> Vec<usize> {
    (0..out.units.len())
        .filter(|&i| out.units[i].team == 0)
        .collect()
}

/// A log of raw little-endian `u32`s.
fn u32s(log: &[u8]) -> Vec<u32> {
    assert_eq!(log.len() % 4, 0, "log is not a sequence of u32s");
    log.chunks(4)
        .map(|c| u32::from_le_bytes(c.try_into().unwrap()))
        .collect()
}

/// (fuel used, ran out of fuel) of every turn of `unit`, in order, from the replay.
fn turns(out: &MatchOutput, unit: usize) -> Vec<(u64, bool)> {
    let team = out.units[unit].team as usize;
    let mut turns = Vec::new();
    for tick in &out.replay.ticks {
        for record in &tick.private[team] {
            if let Record::Fuel {
                unit: u,
                used,
                out_of_fuel,
            } = record
            {
                if *u as usize == unit {
                    turns.push((*used, *out_of_fuel));
                }
            }
        }
    }
    turns
}

#[test]
fn a_bot_that_throws_and_catches_keeps_playing() {
    let out = run(bot("thrower", THROWER), bot("idle", IDLE));
    assert_eq!(out.summary.ticks, TICKS);
    assert!(out.summary.faults.is_empty(), "{:?}", out.summary.faults);
    for id in team_a(&out) {
        let u = &out.units[id];
        assert_eq!(
            (u.turns, u.out_of_fuel_turns),
            (TICKS as u64, 0),
            "unit {id}"
        );
        // one throw caught per turn, its payload (3) delivered every time
        let expected: Vec<u32> = (1..=TICKS).map(|t| 3 * t).collect();
        assert_eq!(u32s(&out.logs[id]), expected, "unit {id}");
        // every turn after the first does the same work, so it costs the same fuel
        let used: Vec<u64> = turns(&out, id).iter().map(|t| t.0).collect();
        assert!(
            used[1..].iter().all(|&f| f == used[1]),
            "unit {id}: {used:?}"
        );
    }
    assert!(
        out.replay.ticks.iter().any(|t| !t.events.is_empty()),
        "the thrower moved"
    );
    ibc_replay::verify::<Match>(&out.replay).unwrap();
    let again = run(bot("thrower", THROWER), bot("idle", IDLE));
    assert_eq!(out.replay.encode(), again.replay.encode());
    assert_eq!(out.units, again.units);
}

#[test]
fn only_the_standard_encoding_is_accepted() {
    ibc_runner::check_wasm::<Match>(&wat::parse_str(THROWER).unwrap()).unwrap();
    let err = ibc_runner::check_wasm::<Match>(&wat::parse_str(LEGACY).unwrap()).unwrap_err();
    let err = format!("{err:#}");
    assert!(
        err.contains("invalid wasm") && err.contains("legacy_exceptions feature required"),
        "{err}"
    );
}
