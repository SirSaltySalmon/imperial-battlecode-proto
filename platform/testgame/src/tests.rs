use super::*;
use ibc_game::{GameInfo, Guest, GuestMemory, Rules};

fn game(seed: u64) -> TestGame {
    TestGame::new(TestRules::builtin(), "", seed).unwrap()
}

/// One tick of what `play` did: the inputs the game recorded, then the hashes after the step.
type Tick = (Vec<RecordedInput>, StateHashes);

/// Every unit pushes, tries a push past `max_step` and stashes each tick; unit 1 faults at the start of tick 3.
fn play(g: &mut TestGame, ticks: u32) -> Vec<Tick> {
    let mut out = Vec::new();
    for t in 0..ticks {
        if t == 3 {
            g.fault(1);
        }
        for unit in g.turn_order() {
            g.push(unit, (t + unit) as i32 % 17 - 8);
            assert_eq!(g.push(unit, 9), ERR_REFUSED);
            g.stash(unit, unit, &[t as u8, unit as u8]);
            g.draw((unit, 0, 1, 2, 3, 4, 5));
        }
        let inputs = g.take_recorded();
        assert_eq!(g.take_debug().len(), g.unit_count() as usize);
        g.step();
        out.push((inputs, g.state_hashes()));
    }
    out
}

#[test]
fn the_same_seed_and_inputs_give_the_same_hashes() {
    let a = play(&mut game(5), 30);
    assert_eq!(a, play(&mut game(5), 30));
    let other = play(&mut game(6), 30);
    assert_ne!(a[0].1.world, other[0].1.world, "the seed places the units");
    assert_eq!(a[0].1.memory, other[0].1.memory);
}

#[test]
fn apply_recorded_replays_take_recorded() {
    let script = play(&mut game(5), 30);
    let inputs = || script.iter().flat_map(|t| &t.0);
    assert!(inputs().any(|i| i.private) && inputs().any(|i| !i.private));
    // Refused inputs are not recorded: no push past `max_step`, nothing from unit 1 once it faulted.
    let late = script[3..].iter().flat_map(|t| &t.0);
    assert!(
        late.clone().all(|i| i.unit != 1),
        "a faulted unit has every input refused"
    );
    assert_eq!(late.count(), 2 * 5 * 27);
    for i in inputs() {
        let decoded = Input::decode(&i.data).unwrap();
        assert_eq!(decoded.is_private(), i.private);
        assert!(
            !matches!(decoded, Input::Push(d) if d.abs() > 8),
            "{decoded:?}"
        );
    }
    let mut g = game(5);
    for (t, (inputs, hashes)) in script.iter().enumerate() {
        if t == 3 {
            g.fault(1);
        }
        for i in inputs {
            g.apply_recorded(i.unit, i.private, &i.data).unwrap();
        }
        assert!(g.take_recorded().is_empty(), "nothing is recorded again");
        g.step();
        assert_eq!(&g.state_hashes(), hashes, "tick {t}");
    }

    let push = Input::Push(1).record(0);
    assert!(g
        .apply_recorded(0, true, &push.data)
        .unwrap_err()
        .contains("push recorded as private"));
    let stash = Input::Stash(0, vec![1]).record(0);
    assert!(g
        .apply_recorded(0, false, &stash.data)
        .unwrap_err()
        .contains("stash recorded as public"));
    let far = Input::Push(9).record(0);
    assert!(g
        .apply_recorded(0, false, &far.data)
        .unwrap_err()
        .contains("refused"));
    assert!(g
        .apply_recorded(99, false, &push.data)
        .unwrap_err()
        .contains("refused"));
    assert!(g
        .apply_recorded(0, false, &[7])
        .unwrap_err()
        .contains("tag 7"));
    assert!(g
        .apply_recorded(0, false, &[0, 2, 0])
        .unwrap_err()
        .contains("trailing"));
}

#[test]
fn a_private_input_changes_only_its_teams_memory_hash() {
    let mut g = game(1);
    let before = g.state_hashes();
    assert_eq!(g.stash(0, 63, &[1]), OK);
    let after = g.state_hashes();
    assert_eq!(
        (after.world, after.memory[1]),
        (before.world, before.memory[1])
    );
    assert_ne!(after.memory[0], before.memory[0]);
    assert_eq!(
        g.stash(0, 63, &[1, 2]),
        ERR_BAD_ARG,
        "past the end of the memory"
    );
    assert_eq!(g.take_recorded(), [Input::Stash(63, vec![1]).record(0)]);
}

#[test]
fn the_match_ends_after_its_ticks_with_the_higher_score() {
    let mut rules = TestRules::builtin();
    (rules.units, rules.ticks, rules.max_step) = (1, 4, 1000);
    let mut g = TestGame::new(rules, "width = 10", 3).unwrap();
    // Each unit on the far half from its team's end.
    assert_eq!((g.push(0, 1000), g.push(1, -1000)), (OK, OK));
    g.step();
    g.step();
    assert_eq!((g.score(), g.finished(), g.winner()), ([2, 2], false, None));
    g.fault(1);
    assert_eq!(g.push(1, 1), ERR_REFUSED);
    g.step();
    g.step();
    assert_eq!(
        (g.score(), g.finished(), g.winner()),
        ([4, 2], true, Some(0))
    );
    assert_eq!(
        g.frame_json(),
        r#"{"tick":4,"pos":[9,0],"faulted":[false,true],"score":[4,2]}"#
    );
    assert_eq!(g.summary_json(), r#"{"score":[4,2],"faulted":1}"#);
}

#[test]
fn rules_rebuild_from_their_sources() {
    let rules = TestRules::builtin();
    assert_eq!(rules.limits().language("zig").fuel_milli, 1000);
    let sources = rules.sources();
    let mut named: Vec<(&str, &str)> = sources
        .iter()
        .map(|(n, t)| (n.as_str(), t.as_str()))
        .collect();
    assert_eq!(
        named.iter().map(|s| s.0).collect::<Vec<_>>(),
        ["match", "limits"]
    );
    named.reverse();
    assert_eq!(
        TestRules::from_sources(&named).unwrap().hash(),
        rules.hash(),
        "any order"
    );
    assert!(TestRules::from_sources(&named[1..])
        .unwrap_err()
        .contains("missing"));
    named.push(named[0]);
    assert!(TestRules::from_sources(&named)
        .unwrap_err()
        .contains("twice"));
    named.pop();
    named.push(("maps", ""));
    assert!(TestRules::from_sources(&named)
        .unwrap_err()
        .contains("unknown"));

    let changed = MATCH_RULES.replace("max_step = 8", "max_step = 9");
    assert_ne!(
        TestRules::parse(&changed, LIMITS_RULES).unwrap().hash(),
        rules.hash()
    );
    let python = format!("{LIMITS_RULES}language = python 3000\n");
    let row = TestRules::parse(MATCH_RULES, &python)
        .unwrap()
        .limits()
        .language("python");
    assert_eq!((row.fuel_milli, row.memory_milli), (3000, 1000));
    for (bad, why) in [
        ("max_step = 8", "max_step = -1"),
        ("units = 3", "units = 3\nunits = 4"),
        ("units = 3", "units = three"),
        ("units = 3", "colour = 3"),
        ("units = 3", "units 3"),
    ] {
        assert!(
            TestRules::parse(&MATCH_RULES.replace(bad, why), LIMITS_RULES).is_err(),
            "{why}"
        );
    }
    let no_units = MATCH_RULES.replace("units = 3", "");
    assert!(TestRules::parse(&no_units, LIMITS_RULES)
        .unwrap_err()
        .contains("units is missing"));
    let upper = format!("{LIMITS_RULES}language = Rust\n");
    assert!(TestRules::parse(MATCH_RULES, &upper)
        .unwrap_err()
        .contains("\"Rust\""));
}

#[test]
fn the_scenario_is_optional_and_hashed_by_its_content() {
    let hash = |s: &str| TestGame::scenario_hash(s);
    assert_eq!(hash(""), hash("# the default\nwidth = 100\n"));
    assert_ne!(hash(""), hash("width = 50"));
    assert!(hash("width = 1").is_err() && hash("height = 3").is_err());
    assert!(TestGame::new(TestRules::builtin(), "width = x", 1).is_err());
    let g = TestGame::new(TestRules::builtin(), "width = 2", 1).unwrap();
    assert!(g.pos.iter().all(|p| (0..2).contains(p)));
}

/// Calls `name` as unit 0 with `args`, on a guest memory of 64 bytes and a scratch buffer that holds `junk`.
fn call(g: &mut TestGame, name: &str, args: &[i32], junk: &[u8]) -> (i32, Vec<u8>) {
    let c = TestGame::host_calls()
        .iter()
        .find(|c| c.name == name)
        .unwrap();
    assert_eq!(c.arity, args.len(), "{name}");
    let (mut bytes, mut scratch) = (vec![0u8; 64], junk.to_vec());
    let mut guest = Guest {
        memory: GuestMemory::new(Some(&mut bytes)),
        scratch: &mut scratch,
    };
    ((c.handler)(g, 0, args, &mut guest), bytes)
}

#[test]
fn host_calls_check_their_arguments_and_guest_memory() {
    let mut g = game(1);
    g.step();
    assert_eq!(call(&mut g, "tick", &[], &[]).0, 1);
    let (n, bytes) = call(&mut g, "read", &[4, 8, 12], &[]);
    assert_eq!(
        (n, &bytes[12..20]),
        (RECORD as i32, &[1, 0, 0, 0, 0, 0, 0, 0][..])
    );
    assert_eq!(
        i32::from_le_bytes(bytes[8..12].try_into().unwrap()),
        g.pos[4]
    );
    assert_eq!(call(&mut g, "read", &[0, 0, 11], &[]).0, ERR_TOO_SMALL);
    assert_eq!(call(&mut g, "read", &[0, 60, 12], &[]).0, ERR_BAD_PTR);
    assert_eq!(call(&mut g, "read", &[6, 0, 12], &[]).0, ERR_BAD_ARG);
    // The record goes after what the scratch buffer holds: the platform hands it over empty.
    assert_eq!(
        call(&mut g, "read", &[0, 0, 64], &[9; 4]).0,
        RECORD as i32 + 4
    );
    assert_eq!(call(&mut g, "push", &[-9], &[]).0, ERR_REFUSED);
    assert_eq!(call(&mut g, "stash", &[0, 60, 8], &[]).0, ERR_BAD_PTR);
    assert_eq!(call(&mut g, "stash", &[60, 0, 8], &[]).0, ERR_BAD_ARG);
    assert_eq!(call(&mut g, "stash", &[0, 0, 8], &[]).0, OK);
    assert_eq!(call(&mut g, "push", &[-8], &[]).0, OK);
    assert_eq!(call(&mut g, "draw", &[1, 2, 3, 4, 5, 6], &[]).0, OK);
    assert_eq!(g.take_debug(), [(0, 1, 2, 3, 4, 5, 6)]);
    let recorded = g.take_recorded();
    assert_eq!(recorded.len(), 2);
    assert_eq!(
        TestGame::recorded_json(&recorded[0].data).unwrap(),
        r#"["stash",0,"0000000000000000"]"#
    );
    assert_eq!(
        TestGame::recorded_json(&recorded[1].data).unwrap(),
        r#"["push",-8]"#
    );
    assert!(TestGame::recorded_json(&[2]).is_err());
}

#[test]
fn the_imports_are_its_own() {
    let info = GameInfo::of::<TestGame>(&TestRules::builtin());
    let names = [
        "end_turn",
        "fuel_remaining",
        "tick",
        "read",
        "push",
        "stash",
        "draw",
        "log",
    ];
    assert_eq!(info.imports, names);
    assert_eq!(
        (info.import_module, info.abi_version, info.engine_version),
        ("testgame", 7, "testgame-1")
    );
    assert_eq!(
        (info.limits.memory_bytes, info.limits.stack_limit),
        (12 << 20, 1 << 15)
    );
    let g = game(1);
    assert_eq!(g.turn_order(), [0, 3, 1, 4, 2, 5]);
    assert_eq!(
        (0..6).map(|u| g.unit_team(u)).collect::<Vec<_>>(),
        [0, 0, 0, 1, 1, 1]
    );
    assert_eq!(
        (
            g.fuel_budget(0),
            game_at(9).fuel_budget(0),
            game_at(10).fuel_budget(0)
        ),
        (1_000_000, 100_000, 1_000_000)
    );
}

fn game_at(tick: u32) -> TestGame {
    let mut g = game(1);
    for _ in 0..tick {
        g.step();
    }
    g
}
