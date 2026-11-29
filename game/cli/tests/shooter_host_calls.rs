//! The shooter's host calls through the runner, checked with tiny hand-written WAT bots: what `get` and the
//! memory calls answer a bot (a map row is never truncated, the draft tick's memory rules) and the one
//! memory write per team the replay keeps of them. Moved from `ibc-runner`'s tests, which play a test game
//! now (`ibc-testgame`); the shooter is tested here, where it meets the platform.

use ibc_engine::{Match, Ruleset};
use ibc_runner::{run_match, BotSpec, MatchConfig, MatchOutput};

const MAP: &str = include_str!("../../../maps/crossfire.ibcmap");
const TICKS: u32 = 40;

/// Ends its turn immediately, forever.
const IDLE: &str = r#"(module
  (import "ibc" "end_turn" (func $end_turn))
  (memory (export "memory") 1)
  (func (export "_start") (loop $l (call $end_turn) (br $l))))"#;

/// On its first turn (the draft tick) checks what the memory calls return: for a read the engine answers
/// before the pointer is looked at, for a write the pointer comes first. Then writes draft memory in two
/// calls and reads it back. Traps if any result is not the expected one.
const MEMCHECK: &str = r#"(module
  (import "ibc" "end_turn" (func $end_turn))
  (import "ibc" "mem_read" (func $read (param i32 i32 i32 i32) (result i32)))
  (import "ibc" "mem_write" (func $write (param i32 i32 i32 i32) (result i32)))
  (memory (export "memory") 1)
  (data (i32.const 100) "\01\02\03\04")
  (func $expect (param $got i32) (param $want i32)
    (if (i32.ne (local.get $got) (local.get $want)) (then unreachable)))
  (func (export "_start")
    ;; 4 GiB from draft memory: out of range, and nothing that size is allocated
    (call $expect (call $read (i32.const 1) (i32.const 0) (i32.const 0) (i32.const -1)) (i32.const 6))
    ;; an unknown scope is refused before the bad pointer is noticed
    (call $expect (call $read (i32.const 7) (i32.const 0) (i32.const -16) (i32.const 16)) (i32.const 1))
    (call $expect (call $read (i32.const 1) (i32.const 0) (i32.const -16) (i32.const 16)) (i32.const 8))
    (call $expect (call $write (i32.const 7) (i32.const 0) (i32.const -16) (i32.const 16)) (i32.const 8))
    ;; team memory is not writable in the draft
    (call $expect (call $write (i32.const 0) (i32.const 0) (i32.const 100) (i32.const 4)) (i32.const 4))
    (call $expect (call $write (i32.const 1) (i32.const 4) (i32.const 100) (i32.const 2)) (i32.const 0))
    (call $expect (call $write (i32.const 1) (i32.const 6) (i32.const 102) (i32.const 2)) (i32.const 0))
    (call $expect (call $read (i32.const 1) (i32.const 4) (i32.const 200) (i32.const 4)) (i32.const 0))
    (call $expect (i32.load (i32.const 200)) (i32.const 0x04030201))
    (loop $l (call $end_turn) (br $l))))"#;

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

/// On its first turn: a map row into a 1-byte buffer (refused), `T_SELF` written past the end of memory
/// (refused), then `T_SELF` into a big enough buffer. Logs the three results, then ends turns forever.
const READER: &str = r#"(module
  (import "ibc" "end_turn" (func $end_turn))
  (import "ibc" "get" (func $get (param i32 i32 i32 i32) (result i32)))
  (import "ibc" "log" (func $log (param i32 i32) (result i32)))
  (memory (export "memory") 1)
  (func (export "_start")
    (i32.store (i32.const 0) (call $get (i32.const 9) (i32.const 0) (i32.const 1024) (i32.const 1)))
    (i32.store (i32.const 4) (call $get (i32.const 1) (i32.const 0) (i32.const 65532) (i32.const 512)))
    (i32.store (i32.const 8) (call $get (i32.const 1) (i32.const 0) (i32.const 1024) (i32.const 512)))
    (drop (call $log (i32.const 0) (i32.const 12)))
    (loop $l (call $end_turn) (br $l))))"#;

#[test]
fn a_refused_get_leaves_nothing_behind_for_the_next() {
    let out = run(bot("reader", READER), bot("idle", IDLE));
    let row = std::mem::size_of::<ibc_abi::UnitInfo>() as i32;
    let expected = [-ibc_abi::ERR_BUFFER_TOO_SMALL, -ibc_abi::ERR_BAD_PTR, row];
    for (id, _) in out.units.iter().enumerate().filter(|(_, u)| u.team == 0) {
        let got: Vec<i32> = out.logs[id][..12]
            .chunks(4)
            .map(|c| i32::from_le_bytes(c.try_into().unwrap()))
            .collect();
        assert_eq!(got, expected, "unit {id}");
    }
}

#[test]
fn memory_calls_check_first_and_the_replay_keeps_one_write_per_team() {
    let out = run(bot("memcheck", MEMCHECK), bot("memcheck", MEMCHECK));
    assert!(out.summary.faults.is_empty(), "{:?}", out.summary.faults);
    let r = &out.replay;
    let writes: Vec<(usize, usize, u32, u32, Vec<u8>)> = (r.ticks.iter().enumerate())
        .flat_map(|(i, t)| t.events.iter().map(move |e| (i, e)))
        .filter_map(|(i, e)| match e {
            ibc_replay::Event::Input {
                unit,
                private: true,
                data,
            } => match ibc_engine::Input::decode(*unit, data) {
                Ok(ibc_engine::Input::MemWrite {
                    unit,
                    scope,
                    off,
                    data,
                }) => Some((i, r.header.unit_team(unit), scope, off, data)),
                other => panic!("a private input that is not a memory write: {other:?}"),
            },
            _ => None,
        })
        .collect();
    // Ten units made two accepted writes each and two refused ones: one input per team is left.
    let draft = |team| (0, team, ibc_abi::MEM_DRAFT, 4, vec![1, 2, 3, 4]);
    assert_eq!(writes, [draft(0), draft(1)]);
    ibc_replay::verify::<Match>(r).unwrap();
}
