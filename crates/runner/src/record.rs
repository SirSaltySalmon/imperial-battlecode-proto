//! The hand-off to `ibc-replay`.
//!
//! KNOWN LIMIT, until `ibc-replay` is generic over the game: the replay format is the shooter's. Its events
//! are `ibc_engine::Input`, `HeaderRules::of` reads an `ibc_engine::Ruleset`, and its header names the
//! scenario a map (`map_hash`, `map_text`) and carries a team size. So the runner records only games whose
//! rules and inputs are the shooter's (`Recorded`), and this is the one module of `src` that names
//! `ibc_engine`.

use crate::WASMTIME_VERSION;
use ibc_game::Game;
use ibc_replay::{BotInfo, Header, HeaderRules, MatchResult, ReplayWriter};

/// A game whose matches `ibc-replay` can record: one with the shooter's rules and inputs.
pub trait Recorded: Game<Input = ibc_engine::Input, Rules = ibc_engine::Ruleset> {}

impl<G: Game<Input = ibc_engine::Input, Rules = ibc_engine::Ruleset>> Recorded for G {}

/// The rules as the header carries them. Read before the rules move into the match.
pub(crate) fn header_rules<G: Recorded>(rules: &G::Rules) -> Option<HeaderRules> {
    HeaderRules::of(rules)
}

/// The header of a match about to start, of `units` units in two teams; `ReplayWriter::finish` writes its
/// result.
pub(crate) fn header<G: Recorded>(
    rules: Option<HeaderRules>,
    ruleset_hash: &str,
    scenario_hash: &str,
    scenario: &str,
    seed: u64,
    bots: [BotInfo; 2],
    units: u32,
) -> Header {
    Header {
        engine_version: G::ENGINE_VERSION.to_string(),
        ruleset_hash: ruleset_hash.to_string(),
        map_hash: scenario_hash.to_string(),
        map_text: scenario.to_string(),
        seed,
        wasmtime_version: WASMTIME_VERSION.to_string(),
        abi_version: G::ABI_VERSION,
        bots,
        result: MatchResult {
            winner: None,
            score: [0, 0],
            ticks: 0,
            finished: false,
        },
        team_size: units / 2,
        redacted: [false, false],
        rules,
    }
}

/// Moves what the game accepted since the last call into the replay (`Game::take_inputs`).
pub(crate) fn take_inputs<G: Recorded>(writer: &mut ReplayWriter, game: &mut G) {
    writer.inputs(game.take_inputs());
}
