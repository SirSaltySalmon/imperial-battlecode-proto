//! `ibc-coordinator`: the platform's coordinator (`ibc_coordinator::cli`) running a ladder of the game this
//! build links (`the-game` in the workspace's Cargo.toml).

use ibc_game::{GameInfo, Rules};

/// The game this coordinator runs a ladder of, under the rules compiled into this build.
fn game() -> GameInfo {
    GameInfo::of::<the_game::Entry>(&Rules::builtin())
}

fn main() -> anyhow::Result<()> {
    ibc_coordinator::cli::run(game())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ibc_coordinator::config::Config;

    /// The shooter's `GameInfo` gives the upload check what the coordinator once read from the ruleset and
    /// from its hand-copied list of the shooter's imports.
    #[test]
    fn the_shooter_is_described_as_the_coordinator_used_to_know_it() {
        let cfg = Config::new(game());
        let imports = [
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
        assert_eq!(
            (cfg.game.import_module, &cfg.game.imports[..]),
            ("ibc", &imports[..])
        );
        assert_eq!(ibc_coordinator::wasmcheck::Abi::of(&cfg.game).ibc, imports);

        let rules = the_game::Ruleset::builtin();
        assert_eq!(cfg.languages(), ["cpp", "rust"]);
        for language in ["rust", "cpp", "default", "zig"] {
            let cap = rules.language(language).memory_cap(rules.memory_bytes);
            assert_eq!(
                (cfg.memory_cap(language), cap),
                (8 << 20, 8 << 20),
                "{language}"
            );
        }
        assert_eq!(cfg.allowance("rust"), Some(rules.language("rust")));
        assert_eq!(cfg.allowance("default"), None);
    }

    /// The modules game/cli/tests/shooter_exceptions.rs gives the shooter's runner pass the upload check in
    /// the standard encoding of exception handling only: the two agree on what a bot may use.
    #[test]
    fn the_upload_check_takes_the_shooters_exception_bots_as_the_runner_does() {
        use ibc_coordinator::wasmcheck::{check_wasm, Limits};
        let limits = Limits {
            max_bytes: 1 << 20,
            max_memory_bytes: 1 << 20,
        };
        let module = |wat: &str| wat::parse_str(wat).unwrap();
        let thrower = module(include_str!("../../../fixtures/exceptions/thrower.wat"));
        assert_eq!(check_wasm(&thrower, &limits, &game()), Ok(()));
        let legacy = module(include_str!("../../../fixtures/exceptions/legacy.wat"));
        let err = check_wasm(&legacy, &limits, &game()).unwrap_err();
        assert!(err.contains("legacy_exceptions"), "{err}");
    }
}
