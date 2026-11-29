//! `ibc new NAME [--lang rust|cpp] [--template starter|example]`: create `bots/NAME` in the workspace
//! around the current directory from one of the game's templates (`game::Template`), embedded in this
//! binary.

use crate::game::{self, Template};
use crate::workspace;
use anyhow::{bail, Context, Result};
use clap::ValueEnum;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Lang {
    Rust,
    Cpp,
}

#[derive(clap::Args)]
pub struct NewArgs {
    /// Bot name: lowercase letters, digits, `-` and `_`, starting with a letter
    name: String,
    #[arg(long, value_enum, default_value_t = Lang::Rust)]
    lang: Lang,
    #[arg(long, value_enum, default_value_t = Template::default())]
    template: Template,
}

/// Crate names (with `-` read as `_`) of the Rust standard library; the SDK's are `game::SDK_CRATES`.
const RESERVED: &[&str] = &["std", "core", "alloc", "test", "proc_macro"];

/// Rust keywords, strict and reserved: a crate named after one cannot be named in Rust code (a Rust bot's
/// `main.rs` names its crate).
const KEYWORDS: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern",
    "false", "fn", "for", "gen", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut",
    "pub", "ref", "return", "self", "static", "struct", "super", "trait", "true", "try", "type",
    "unsafe", "use", "where", "while", "abstract", "become", "box", "do", "final", "macro",
    "override", "priv", "typeof", "unsized", "virtual", "yield",
];

pub fn validate_name(name: &str) -> Result<()> {
    let mut chars = name.chars();
    let ok = name.len() <= 64
        && chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    if !ok {
        bail!("bot name {name:?}: use up to 64 lowercase letters, digits, `-` and `_`, starting with a letter");
    }
    let krate = name.replace('-', "_");
    if [RESERVED, game::SDK_CRATES, KEYWORDS]
        .iter()
        .any(|names| names.contains(&krate.as_str()))
    {
        bail!("bot name {name:?} is taken by the SDK, the Rust standard library or a Rust keyword; pick another");
    }
    if is_windows_device(name) {
        bail!("bot name {name:?} is a reserved device name on Windows; pick another");
    }
    Ok(())
}

/// `con`, `nul`, `com1` and friends cannot be directory names on Windows.
fn is_windows_device(name: &str) -> bool {
    let numbered = |prefix: &str| {
        name.strip_prefix(prefix)
            .is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit() && n != "0")
    };
    ["con", "prn", "aux", "nul"].contains(&name) || numbered("com") || numbered("lpt")
}

/// Create `root/bots/name`. Fails if it exists.
pub fn create(root: &Path, name: &str, lang: Lang, template: Template) -> Result<PathBuf> {
    validate_name(name)?;
    let dir = root.join("bots").join(name);
    if dir.exists() {
        bail!("{} already exists", dir.display());
    }
    for (rel, content) in game::bot_files(name, lang, template) {
        let path = dir.join(rel);
        std::fs::create_dir_all(path.parent().unwrap())
            .with_context(|| format!("creating {}", dir.display()))?;
        std::fs::write(&path, content).with_context(|| format!("writing {}", path.display()))?;
    }
    Ok(dir)
}

pub fn run(args: NewArgs) -> Result<()> {
    let Some(root) = workspace::find(Path::new(".")) else {
        bail!("not inside an ibc workspace: run `ibc init` first (it writes the SDK the bot builds against)");
    };
    let dir = create(&root, &args.name, args.lang, args.template)?;
    // As a path from the current directory when it is below it (the usual case: run from the root).
    let cwd = std::path::absolute(".")?;
    let shown = dir.strip_prefix(&cwd).unwrap_or(&dir).display();
    println!("created {shown}");
    println!("build it:  ibc build {shown}");
    println!("play it:   ibc run {shown}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        for good in ["mybot", "my-bot", "b2_x", "console", "com0", "com12"] {
            validate_name(good).unwrap();
        }
        for bad in [
            "",
            "2bot",
            "MyBot",
            "my bot",
            "../x",
            "std",
            "ref",
            "self",
            "con",
            "com1",
            &"a".repeat(65),
        ] {
            assert!(validate_name(bad).is_err(), "{bad:?} should be rejected");
        }
        for sdk in game::SDK_CRATES {
            assert!(validate_name(sdk).is_err(), "{sdk:?} should be rejected");
            assert!(
                validate_name(&sdk.replace('_', "-")).is_err(),
                "{sdk:?} should be rejected"
            );
        }
    }
}
