//! The replay container on a game it knows nothing of: matches of the test game (`ibc-testgame`) recorded
//! with scripted inputs, encoded, redacted and verified. What the shooter's inputs look like in a replay is
//! tested where the two meet, in ibc-cli's tests/shooter_replay.rs.

use ibc_replay::*;
use ibc_testgame::{Input, TestGame, TestRules, ERR_REFUSED, LIMITS_RULES, MATCH_RULES};

const SCENARIO: &str = "width = 60\n";

/// The test game's input behind a recorded event, if it is one, with its unit.
fn input(e: &Event) -> Option<(u32, Input)> {
    match e {
        Event::Input { unit, data, .. } => Some((*unit, Input::decode(data).unwrap())),
        Event::Fault(_) => None,
    }
}

/// The unit of a recorded stash.
fn stasher(e: &Event) -> Option<u32> {
    match input(e)? {
        (unit, Input::Stash(..)) => Some(unit),
        (_, Input::Push(_)) => None,
    }
}

fn verify(r: &Replay) -> Result<(), String> {
    ibc_replay::verify::<TestGame>(r)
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
        engine_version: TestGame::ENGINE_VERSION.into(),
        ruleset_hash: hash_hex(TestRules::builtin().hash()),
        scenario_hash: hash_hex(TestGame::scenario_hash(SCENARIO).unwrap()),
        scenario: SCENARIO.into(),
        seed: 7,
        wasmtime_version: String::new(),
        abi_version: TestGame::ABI_VERSION,
        bots: [bot("a"), bot("b")],
        result: MatchResult { winner: None, score: [0, 0], ticks: 0, finished: false },
        team_size: TestGame::new(TestRules::builtin(), SCENARIO, 7).unwrap().unit_count() / 2,
        redacted: [false, false],
        rules: HeaderRules::of(&TestRules::builtin()),
    }
}

/// Drive a match with scripted inputs (no bots) and record it. Every unit pushes every tick, also too far on
/// every third tick (refused), stashes every fifth tick and draws; unit 1 faults in tick 3.
fn record(ticks: u32) -> Replay {
    let mut m = TestGame::new(TestRules::builtin(), SCENARIO, 7).unwrap();
    let mut w = ReplayWriter::new(header());
    for t in 0..ticks {
        for unit in m.turn_order() {
            m.push(unit, ((t * 997 + unit * 13) % 17) as i32 - 8);
            if t % 3 == 0 {
                assert_eq!(m.push(unit, 9), ERR_REFUSED);
            }
            if t % 5 == 0 {
                m.stash(unit, unit, &[t as u8, unit as u8]);
            }
            m.draw((unit, 1, 0, 0, t as i32, unit as i32, 0xff0000));
            let team = m.unit_team(unit) as usize;
            w.record(team, Record::Log { unit, text: format!("t{t} u{unit}\n").into_bytes() });
            w.record(team, Record::Fuel { unit, used: 1000 + t as u64, out_of_fuel: t % 7 == 0 });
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
    w.finish(MatchResult { winner: m.winner(), score: m.score(), ticks, finished: m.finished() })
}

#[test]
fn sha256_known_vector() {
    assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
}

#[test]
fn encode_decode_roundtrip() {
    let mut r = record(40);
    // every event kind and extreme values survive; the container does not read an input's bytes
    r.ticks[0].events.push(Event::Input { unit: u32::MAX, private: false, data: vec![0xff; 300] });
    r.ticks[0].events.push(Event::Input { unit: 3, private: true, data: Vec::new() });
    r.ticks[0].events.push(Event::Fault(0));
    let bytes = r.encode();
    assert_eq!(&bytes[..4], b"IBCR");
    let back = Replay::decode(&bytes).unwrap();
    assert_eq!(back, r);
    assert_eq!(back.encode(), bytes);
}

#[test]
fn verify_accepts_a_recorded_match() {
    let r = record(120);
    assert!(r.ticks.iter().any(|t| !t.events.is_empty()));
    verify(&r).unwrap();
    verify(&Replay::decode(&r.encode()).unwrap()).unwrap();
}

#[test]
fn verify_rejects_tampering() {
    let good = record(60);

    let mut r = good.clone();
    r.ticks[30].hashes.world ^= 1;
    assert!(verify(&r).unwrap_err().contains("tick 30"));

    let mut r = good.clone();
    r.header.seed += 1;
    assert!(verify(&r).is_err());

    let mut r = good.clone();
    r.header.result.score[0] += 1;
    assert!(verify(&r).unwrap_err().contains("score"));

    let mut r = good.clone();
    r.header.ruleset_hash = hash_hex(1);
    assert!(verify(&r).unwrap_err().contains("ruleset"));

    // So is a dropped fault: whether a unit faulted is part of the world.
    let mut r = good.clone();
    r.ticks[3].events.retain(|e| !matches!(e, Event::Fault(_)));
    assert!(verify(&r).is_err());

    let mut r = good;
    r.header.scenario = "width = 61\n".into();
    assert!(verify(&r).unwrap_err().contains("scenario hash mismatch"));
}

#[test]
fn decode_rejects_garbage() {
    assert!(Replay::decode(b"nope").is_err());
    assert!(Replay::decode(b"IBCR\x09\0\0\0").is_err());
    let mut bytes = record(5).encode();
    bytes.truncate(bytes.len() - 3);
    assert!(Replay::decode(&bytes).is_err());
    // Format 2 is not read.
    let mut old = record(5).encode();
    old[4] = 2;
    assert!(Replay::decode(&old).unwrap_err().contains("format version 2"));
}

#[test]
fn an_input_the_game_would_not_have_recorded_fails_verification() {
    let r = record(20);
    let at = r.ticks.iter().position(|t| !t.events.is_empty()).unwrap();
    let fails = |e: RecordedInput, why: &str| {
        let mut bad = r.clone();
        bad.ticks[at].events.insert(0, Event::Input { unit: e.unit, private: e.private, data: e.data });
        let err = verify(&bad).unwrap_err();
        assert!(err.contains(&format!("unit 0 in tick {at}")) && err.contains(why), "{err}");
    };
    fails(RecordedInput { unit: 0, private: false, data: vec![7] }, "tag 7");
    // Only accepted inputs are recorded, so one the game refuses means the replay diverged.
    fails(Input::Push(9).record(0), "refused");
    // Privacy is the game's to say: a stash marked public would survive redaction.
    let mut stash = Input::Stash(0, vec![1]).record(0);
    stash.private = false;
    fails(stash, "a stash recorded as public");
}

#[test]
fn records_round_trip_and_are_split_by_team() {
    let r = record(12);
    let team_size = r.header.team_size;
    for t in &r.ticks {
        for (team, recs) in t.private.iter().enumerate() {
            assert!(!recs.is_empty());
            for rec in recs {
                let unit = match rec {
                    Record::Log { unit, .. } | Record::Fuel { unit, .. } => *unit,
                    Record::Draw(d) => d.0,
                };
                assert_eq!((unit >= team_size) as usize, team, "{rec:?} filed under the wrong team");
            }
        }
    }
    assert!(r.ticks[0].private[0].iter().any(|rec| matches!(rec, Record::Draw(_))));
    assert_eq!(Replay::decode(&r.encode()).unwrap(), r);
}

#[test]
fn header_rules_round_trip() {
    let r = record(3);
    let back = Replay::decode(&r.encode()).unwrap();
    let rules = back.header.rules.as_ref().expect("header carries the rules");
    let names: Vec<&str> = rules.0.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["match", "limits"]);
    assert_eq!(rules.parse::<TestRules>().unwrap().hash(), TestRules::builtin().hash());
    assert_eq!(back.rules::<TestRules>().unwrap().hash(), TestRules::builtin().hash());

    // Header rules are what re-simulation uses: a changed rule that the header hash agrees with is accepted
    // even though this build's built-in rules differ...
    let mut changed = back.clone();
    let h = changed.header.rules.as_mut().unwrap();
    let source = &mut h.0[0].text;
    *source = source.replace("max_step = 8", "max_step = 9");
    let other = h.parse::<TestRules>().unwrap();
    assert_ne!(other.hash(), TestRules::builtin().hash());
    changed.header.ruleset_hash = hash_hex(other.hash());
    assert_eq!(changed.rules::<TestRules>().unwrap().hash(), other.hash());
    // ...but rules that do not hash to the header's ruleset hash are not.
    changed.header.ruleset_hash = hash_hex(TestRules::builtin().hash());
    assert!(changed.rules::<TestRules>().unwrap_err().contains("ruleset mismatch"));
    // Nor are sources the game cannot read.
    changed.header.rules.as_mut().unwrap().0.pop();
    assert!(changed.rules::<TestRules>().unwrap_err().contains("do not parse"));

    // Without header rules the reader falls back to its built-in rules.
    let mut old = back;
    old.header.rules = None;
    verify(&old).unwrap();

    // Rules edited after parsing have no trustworthy source; rules parsed from other texts do.
    let mut edited = TestRules::builtin();
    edited.ticks += 1;
    assert!(HeaderRules::of(&edited).is_none());
    let longer = TestRules::parse(&MATCH_RULES.replace("ticks = 200", "ticks = 201"), LIMITS_RULES).unwrap();
    assert_eq!(HeaderRules::of(&longer).unwrap().parse::<TestRules>().unwrap().hash(), edited.hash());
}

#[test]
fn records_do_not_change_state_hashes() {
    let full = record(60);
    let mut bare = full.clone();
    for t in &mut bare.ticks {
        t.private = Default::default();
    }
    verify(&bare).unwrap();
    // Debug drawings in the game are not state either.
    let mut a = TestGame::new(TestRules::builtin(), SCENARIO, 7).unwrap();
    let mut b = TestGame::new(TestRules::builtin(), SCENARIO, 7).unwrap();
    for _ in 0..30 {
        for unit in a.turn_order() {
            a.draw((unit, 2, 5, 6, 7, 8, 0x00ff00));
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
    let stashes = |r: &Replay, team: usize| {
        r.ticks
            .iter()
            .flat_map(|t| &t.events)
            .filter(|e| stasher(e).is_some_and(|unit| r.header.unit_team(unit) == team))
            .count()
    };
    // The test game's stashes are its private inputs, its pushes public.
    for e in full.ticks.iter().flat_map(|t| &t.events) {
        if let Event::Input { private, .. } = e {
            assert_eq!(*private, stasher(e).is_some());
        }
    }
    assert!(stashes(&full, 0) > 0 && stashes(&full, 1) > 0);
    for keep in [Keep::Team(0), Keep::Team(1), Keep::None, Keep::Both] {
        let view = full.view(keep);
        let back = Replay::decode(&view.encode()).unwrap();
        assert_eq!(back, view);
        verify(&back).unwrap_or_else(|e| panic!("{keep:?}: {e}"));
        for team in 0..2 {
            let kept = keep == Keep::Both || keep == Keep::Team(team);
            assert_eq!(back.header.redacted[team], !kept);
            assert_eq!(back.header.bots[team].sha256.is_empty(), !kept, "module identity");
            assert_eq!(stashes(&back, team) > 0, kept, "{keep:?} team {team}");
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
            Event::Input { private: true, data, .. } => Some(data),
            _ => None,
        })
        // The last one: a later stash over the same bytes would leave no trace of a change to an earlier one.
        .last()
        .expect("team B stash");
    // The stashed bytes are the end of the input.
    *write.last_mut().unwrap() ^= 0x55;
    assert!(verify(&r).unwrap_err().contains("team B memory hash"));

    // Dropping it is caught as well, and so is a forged memory hash of the kept team.
    let mut r = view.clone();
    for t in &mut r.ticks {
        t.events.retain(|e| !matches!(e, Event::Input { private: true, .. }));
    }
    assert!(verify(&r).is_err());
    let mut r = view;
    r.ticks[10].hashes.memory[1] ^= 1;
    assert!(verify(&r).unwrap_err().contains("tick 10"));
}

#[test]
fn records_json_lists_only_kept_teams() {
    // The first stashes are on tick 0.
    let full = record(11);
    let json = |r: &Replay, private_inputs| -> serde_json::Value {
        serde_json::from_str(&records_json::<TestGame>(r, private_inputs).unwrap()).unwrap()
    };
    let all = json(&full, true);
    assert!(!all["logs"].as_array().unwrap().is_empty());
    // A private input after its tick and unit, with the fields the game gives it: kind, offset, hex bytes.
    let row = all["mem"][0].as_array().unwrap();
    assert_eq!((row.len(), &row[0], &row[2]), (5, &serde_json::json!(0), &serde_json::json!("stash")));
    assert!(row[1].is_u64() && row[3].is_u64() && row[4].as_str().unwrap().starts_with("00"), "{row:?}");
    let none = json(&full.view(Keep::None), true);
    for key in ["logs", "fuel", "draws", "mem"] {
        assert!(none[key].as_array().unwrap().is_empty(), "{key}");
    }
    assert_eq!(none["redacted"], serde_json::json!([true, true]));
    assert!(json(&full, false).get("mem").is_none());

    // A private input the game cannot read is an error, not a silent gap.
    let mut bad = full.clone();
    bad.ticks[2].events.push(Event::Input { unit: 1, private: true, data: vec![9] });
    assert!(records_json::<TestGame>(&bad, true).unwrap_err().contains("unit 1 in tick 2"));
}

#[test]
fn a_recorded_match_keeps_only_accepted_inputs_and_simulating_keeps_none() {
    let r = record(40);
    let max_step = TestRules::builtin().max_step;
    for (i, t) in r.ticks.iter().enumerate() {
        let pushes: Vec<(u32, i32)> = t
            .events
            .iter()
            .filter_map(|e| match input(e)? {
                (unit, Input::Push(d)) => Some((unit, d)),
                (_, Input::Stash(..)) => None,
            })
            .collect();
        // One push per unit and tick: none of the refused ones, and none of unit 1 after its fault.
        let units = if i <= 3 { 6 } else { 5 };
        assert_eq!(pushes.len(), units, "tick {i}: {pushes:?}");
        assert!(pushes.iter().all(|&(u, d)| d.unsigned_abs() <= max_step && (i <= 3 || u != 1)), "tick {i}");
    }
    let mut m = r.simulate::<TestGame>(|_| {}).unwrap();
    assert!(m.take_recorded().is_empty(), "re-simulation keeps no copy of the inputs");
}
