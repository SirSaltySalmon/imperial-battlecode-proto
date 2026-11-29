// The game's part of the participant kit, as `build.rs` packs it: not a module, `build.rs` reads it with
// `include!`. `participant_kit.rs` turns these files into what `ibc init` and `ibc new` write.

/// (directory relative to the repo root, file pattern), as `build.rs` documents the patterns: the Rust SDK
/// and the ABI crate it depends on, the C++ headers, the map pool, the participant docs and the ruleset they
/// link to, the reference bots the `example` templates come from, and the bot templates.
const GAME_KIT: &[(&str, &str)] = &[
    ("sdk/rust", "Cargo.toml"),
    ("sdk/rust", "README.md"),
    ("sdk/rust/src", "**/*.rs"),
    ("crates/abi", "Cargo.toml"),
    ("crates/abi/src", "**/*.rs"),
    ("sdk/cpp", "*.h"),
    ("sdk/cpp", "README.md"),
    ("maps", "*.ibcmap"),
    ("docs", "RULES.md"),
    ("docs", "ABI.md"),
    ("docs", "PARTICIPANTS.md"),
    ("docs/rules", "*.md"),
    ("rules", "*.toml"),
    ("bots/rusher/src", "*.rs"),
    ("bots/cpp-starter/src", "*.cpp"),
    ("crates/cli/src/game/templates", "**"),
];
