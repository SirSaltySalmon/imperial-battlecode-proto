//! The shooter's inputs in a replay: that only accepted calls become inputs (memory writes merged per team
//! and scope, `MAX_ACTS` actions a tick), that its memory writes are private and change only their team's
//! memory hash (so the redacted views the coordinator serves still verify), what `ibc replay records` lists
//! of them, the errors of an input the shooter would not have recorded, and that its debug drawings are not
//! state. Moved from `ibc-replay`'s tests, which record a test game now (`ibc-testgame`); the shooter is
//! tested here, where it meets the platform.

use ibc_engine::{Input, Map, Match, Ruleset};
use ibc_replay::*;

const MAP: &str = include_str!("../../../maps/crossfire.ibcmap");

/// The shooter's input behind a recorded event, if it is one.
fn input(e: &Event) -> Option<Input> {
    match e {
        Event::Input { unit, data, .. } => Some(Input::decode(*unit, data).unwrap()),
        Event::Fault(_) => None,
    }
}

fn verify(r: &Replay) -> Result<(), String> {
    ibc_replay::verify::<Match>(r)
}

fn header() -> Header {
    let bot = |n: &str| BotInfo {
        name: n.into(),
        sha256: sha256_hex(n.as_bytes()),
        fuel_multiplier: 1.0,
        language: "rust".into(),
        memory_multiplier: 1.0,
    };
    Header {
        engine_version: ibc_engine::ENGINE_VERSION.into(),
        ruleset_hash: hash_hex(Ruleset::builtin().hash()),
        scenario_hash: hash_hex(Map::parse(MAP).unwrap().hash()),
        scenario: MAP.into(),
        seed: 7,
        wasmtime_version: String::new(),
        abi_version: ibc_engine::abi::ABI_VERSION,
        bots: [bot("a"), bot("b")],
        result: MatchResult {
            winner: None,
            score: [0, 0],
            ticks: 0,
            finished: false,
        },
        team_size: Match::new(Ruleset::builtin(), Map::parse(MAP).unwrap(), 7).unit_count() / 2,
        redacted: [false, false],
        rules: HeaderRules::of(&Ruleset::builtin()),
    }
}

/// Drive a match with scripted inputs (no bots) and record it.
fn record(ticks: u32) -> Replay {
    use ibc_engine::abi::Host;
    let mut m = Match::new(Ruleset::builtin(), Map::parse(MAP).unwrap(), 7);
    let mut w = ReplayWriter::new(header());
    for t in 0..ticks {
        for unit in m.turn_order() {
            m.act(
                unit,
                ibc_engine::abi::A_MOVE,
                ((t * 997 + unit * 13) % 65536) as i32,
                200,
                0,
            );
            if t % 5 == 0 {
                m.mem_write(
                    unit,
                    ibc_engine::abi::MEM_TEAM,
                    unit,
                    &[t as u8, unit as u8],
                );
            }
            m.debug_draw(
                unit,
                ibc_engine::abi::DEBUG_LINE,
                0,
                0,
                t as i32,
                unit as i32,
                0xff0000,
            );
            let team = m.unit_team(unit) as usize;
            w.record(
                team,
                Record::Log {
                    unit,
                    text: format!("t{t} u{unit}\n").into_bytes(),
                },
            );
            w.record(
                team,
                Record::Fuel {
                    unit,
                    used: 1000 + t as u64,
                    out_of_fuel: t % 7 == 0,
                },
            );
        }
        if t == 3 {
            w.inputs(m.take_recorded());
            w.fault(1);
            m.fault(1);
        }
        w.inputs(m.take_recorded());
        w.draws(m.take_debug());
        m.step();
        w.end_tick(m.state_hashes());
    }
    w.finish(MatchResult {
        winner: m.winner(),
        score: m.score(),
        ticks,
        finished: m.finished(),
    })
}

#[test]
fn an_input_the_game_would_not_have_recorded_fails_verification() {
    let r = record(20);
    let at = r.ticks.iter().position(|t| !t.events.is_empty()).unwrap();
    let fails = |e: RecordedInput, why: &str| {
        let mut bad = r.clone();
        bad.ticks[at].events.insert(
            0,
            Event::Input {
                unit: e.unit,
                private: e.private,
                data: e.data,
            },
        );
        let err = verify(&bad).unwrap_err();
        assert!(
            err.contains(&format!("unit 0 in tick {at}")) && err.contains(why),
            "{err}"
        );
    };
    fails(
        RecordedInput {
            unit: 0,
            private: false,
            data: vec![7],
        },
        "tag 7",
    );
    // Only accepted inputs are recorded, so one the game refuses means the replay diverged.
    fails(
        Input::Act {
            unit: 0,
            kind: 999,
            a: 0,
            b: 0,
            c: 0,
        }
        .into_recorded(),
        "refused",
    );
    // Privacy is the game's to say: a memory write marked public would survive redaction.
    let mut write = Input::MemWrite {
        unit: 0,
        scope: ibc_engine::abi::MEM_TEAM,
        off: 0,
        data: vec![1],
    }
    .into_recorded();
    write.private = false;
    fails(write, "a memory write recorded as public");
}

#[test]
fn records_do_not_change_state_hashes() {
    let full = record(60);
    let mut bare = full.clone();
    for t in &mut bare.ticks {
        t.private = Default::default();
    }
    verify(&bare).unwrap();
    // Debug drawings in the engine are not state either.
    use ibc_engine::abi::Host;
    let mut a = Match::new(Ruleset::builtin(), Map::parse(MAP).unwrap(), 7);
    let mut b = Match::new(Ruleset::builtin(), Map::parse(MAP).unwrap(), 7);
    for _ in 0..30 {
        for unit in a.turn_order() {
            a.debug_draw(unit, ibc_engine::abi::DEBUG_DOT, 5, 6, 7, 8, 0x00ff00);
        }
        assert_eq!(a.state_hashes(), b.state_hashes());
        a.step();
        b.step();
    }
    assert_eq!(a.state_hash(), b.state_hash());
}

#[test]
fn redacted_replays_verify() {
    let full = record(80);
    let mem_writes = |r: &Replay, team: usize| {
        r.ticks
            .iter()
            .flat_map(|t| &t.events)
            .filter(|e| matches!(input(e), Some(Input::MemWrite { unit, .. }) if r.header.unit_team(unit) == team))
            .count()
    };
    // The shooter's memory writes are its private inputs, its actions public.
    for e in full.ticks.iter().flat_map(|t| &t.events) {
        if let Event::Input { private, .. } = e {
            assert_eq!(*private, matches!(input(e), Some(Input::MemWrite { .. })));
        }
    }
    assert!(mem_writes(&full, 0) > 0 && mem_writes(&full, 1) > 0);
    for keep in [Keep::Team(0), Keep::Team(1), Keep::None, Keep::Both] {
        let view = full.view(keep);
        let back = Replay::decode(&view.encode()).unwrap();
        assert_eq!(back, view);
        verify(&back).unwrap_or_else(|e| panic!("{keep:?}: {e}"));
        for team in 0..2 {
            let kept = keep == Keep::Both || keep == Keep::Team(team);
            assert_eq!(back.header.redacted[team], !kept);
            assert_eq!(
                back.header.bots[team].sha256.is_empty(),
                !kept,
                "module identity"
            );
            assert_eq!(mem_writes(&back, team) > 0, kept, "{keep:?} team {team}");
            assert_eq!(back.ticks.iter().any(|t| !t.private[team].is_empty()), kept);
            assert_eq!(back.ticks.iter().all(|t| t.hashes.memory[team] == 0), !kept);
        }
    }
    // A redacted file is smaller, and redacting twice changes nothing.
    let public = full.view(Keep::None);
    assert!(public.encode().len() < full.encode().len());
    assert_eq!(public.view(Keep::Team(0)), public);
}

#[test]
fn tampering_with_a_kept_memory_write_fails() {
    let full = record(40);
    let view = full.view(Keep::Team(1));
    let mut r = view.clone();
    let write = r
        .ticks
        .iter_mut()
        .flat_map(|t| &mut t.events)
        .filter_map(|e| match e {
            Event::Input {
                private: true,
                data,
                ..
            } => Some(data),
            _ => None,
        })
        // The last one: team memory is zeroed at round start, so a write before it may leave no trace.
        .last()
        .expect("team B memory write");
    // The written bytes are the end of the input.
    *write.last_mut().unwrap() ^= 0x55;
    assert!(verify(&r).unwrap_err().contains("team B memory hash"));

    // Dropping it is caught as well, and so is a forged memory hash of the kept team.
    let mut r = view.clone();
    for t in &mut r.ticks {
        t.events
            .retain(|e| !matches!(e, Event::Input { private: true, .. }));
    }
    assert!(verify(&r).is_err());
    let mut r = view;
    r.ticks[10].hashes.memory[1] ^= 1;
    assert!(verify(&r).unwrap_err().contains("tick 10"));
}

#[test]
fn records_json_lists_only_kept_teams() {
    // The first accepted team-memory write is on tick 10: ticks 0 and 5 are the draft and the buy phase.
    let full = record(11);
    let json = |r: &Replay, private_inputs| -> serde_json::Value {
        serde_json::from_str(&records_json::<Match>(r, private_inputs).unwrap()).unwrap()
    };
    let all = json(&full, true);
    assert!(!all["logs"].as_array().unwrap().is_empty());
    // A memory write as `ibc replay records` has always listed it: tick, unit, scope, offset, hex bytes.
    let row = all["mem"][0].as_array().unwrap();
    assert_eq!(
        (row.len(), &row[0], &row[2]),
        (
            5,
            &serde_json::json!(10),
            &serde_json::json!(ibc_engine::abi::MEM_TEAM)
        )
    );
    assert!(
        row[1].is_u64() && row[3].is_u64() && row[4].as_str().unwrap().starts_with("0a"),
        "{row:?}"
    );
    let none = json(&full.view(Keep::None), true);
    for key in ["logs", "fuel", "draws", "mem"] {
        assert!(none[key].as_array().unwrap().is_empty(), "{key}");
    }
    assert_eq!(none["redacted"], serde_json::json!([true, true]));
    assert!(json(&full, false).get("mem").is_none());

    // A private input the game cannot read is an error, not a silent gap.
    let mut bad = full.clone();
    bad.ticks[2].events.push(Event::Input {
        unit: 1,
        private: true,
        data: vec![9],
    });
    assert!(records_json::<Match>(&bad, true)
        .unwrap_err()
        .contains("unit 1 in tick 2"));
}

#[test]
fn refused_calls_leave_no_input_and_writes_are_kept_once_per_team_and_scope() {
    use ibc_engine::abi::*;
    let mut m = Match::new(Ruleset::builtin(), Map::parse(MAP).unwrap(), 7);
    let team_b = m.unit_count() / 2;
    // The draft tick: moves and team memory are refused, and so is a bad scope or range.
    assert_eq!(m.act(0, A_MOVE, 0, 100, 0), ERR_NOT_ALLOWED);
    assert_eq!(m.mem_write(0, MEM_TEAM, 0, &[1; 1 << 20]), ERR_NOT_ALLOWED);
    assert_eq!(m.mem_write(0, 9, 0, &[1]), ERR_BAD_ARG);
    assert_eq!(m.mem_write(0, MEM_DRAFT, 1020, &[1; 8]), ERR_OUT_OF_RANGE);
    assert!(m.take_inputs().is_empty());
    // Three writes of team A become one input over their span, under the unit that wrote last.
    assert_eq!(m.mem_write(0, MEM_DRAFT, 8, &[1, 2, 3]), OK);
    assert_eq!(m.mem_write(1, MEM_DRAFT, 4, &[9]), OK);
    assert_eq!(m.mem_write(0, MEM_DRAFT, 9, &[7]), OK);
    assert_eq!(m.mem_write(team_b, MEM_DRAFT, 0, &[5]), OK);
    assert_eq!(m.act(0, A_DRAFT, 1, 0, 0), OK);
    let draft = |unit, off, data: &[u8]| Input::MemWrite {
        unit,
        scope: MEM_DRAFT,
        off,
        data: data.to_vec(),
    };
    assert_eq!(
        m.take_inputs(),
        [
            Input::Act {
                unit: 0,
                kind: A_DRAFT,
                a: 1,
                b: 0,
                c: 0
            },
            draft(0, 4, &[9, 0, 0, 0, 1, 7, 3]),
            draft(team_b, 0, &[5])
        ]
    );
    assert!(m.take_inputs().is_empty());

    // In the action phase a unit gets MAX_ACTS accepted actions a tick; the rest are refused and not kept.
    while !m.world.in_action() {
        m.step();
    }
    for i in 0..ibc_engine::MAX_ACTS {
        assert_eq!(m.act(0, A_MOVE, i as i32, 100, 0), OK);
    }
    assert_eq!(m.act(0, A_FACE, 0, 0, 0), ERR_NOT_ALLOWED);
    assert_eq!(m.act(2, A_FACE, 0, 0, 0), OK, "the cap is per unit");
    assert_eq!(m.take_inputs().len(), ibc_engine::MAX_ACTS as usize + 1);
    m.step();
    assert_eq!(m.act(0, A_FACE, 0, 0, 0), OK, "and per tick");
}

#[test]
fn a_recorded_match_keeps_only_accepted_inputs_and_simulating_keeps_none() {
    let r = record(40);
    // Tick 0 is the draft: every move and team-memory write of `record` is refused there.
    assert!(r.ticks[0].events.is_empty(), "{:?}", r.ticks[0].events);
    for (i, t) in r.ticks.iter().enumerate() {
        let mut writes: Vec<(usize, u32)> = t
            .events
            .iter()
            .filter_map(|e| match input(e) {
                Some(Input::MemWrite { unit, scope, .. }) => {
                    Some((r.header.unit_team(unit), scope))
                }
                _ => None,
            })
            .collect();
        let n = writes.len();
        writes.dedup();
        assert_eq!(
            writes.len(),
            n,
            "tick {i}: more than one write per team and scope"
        );
        assert_eq!(n > 0, i % 5 == 0 && i >= 10, "tick {i}");
    }
    let mut m = r.simulate::<Match>(|_| {}).unwrap();
    assert!(
        m.take_inputs().is_empty(),
        "re-simulation keeps no copy of the inputs"
    );
}
