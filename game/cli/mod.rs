//! The game this `ibc` plays, the shooter, as the rest of the CLI sees it. Everything that knows the shooter
//! is under this directory, and the rest of the CLI reaches it only through what this file declares: the
//! game itself (`TheGame`, driven through `ibc_game::Game`), its own commands, the routes it adds to
//! `ibc view` and its participant kit. A fork for another game points `TheGame` at its own game, provides
//! the items below for it and deletes the rest of the directory.

mod editor;
mod participant_kit;
mod play;
#[cfg(test)]
mod sdk_tests;

pub use editor::{ViewArgs, ViewRoutes};
pub use participant_kit::{
    bot_files, cpp_headers, default_map, doc_files, maps, sdk_files, starting_files, Template,
    GUIDE, MAP_EXT, SDK_CRATES, SDK_DIRS,
};

/// The game: the one line a fork changes.
pub type TheGame = ibc_engine::Entry;

/// The game's own commands, beside the platform's.
#[derive(clap::Subcommand)]
pub enum Command {
    /// Play alongside your team's bot in the browser: ibc play TEAM_BOT OPPONENT [--map M] [--unit SLOT] ...
    Play {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
}

pub fn run(command: Command) -> anyhow::Result<()> {
    match command {
        Command::Play { args } => play::run(args),
    }
}

/// The name a scenario gives itself, for listings: a map's `name:` header line, or "" without one.
pub fn scenario_name(text: &str) -> String {
    text.lines()
        .find_map(|l| l.strip_prefix("name:"))
        .unwrap_or("")
        .trim()
        .to_string()
}
