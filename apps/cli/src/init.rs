//! `ibc init [DIR]`: make (or refresh) a participant workspace from the game's kit (`game::sdk_files` and
//! the rest).
//!
//! ```text
//! ibc.toml        version pin, `ibc run` defaults          written once, then only the pin moves
//! bots/starter/   a starter bot                            only when bots/ has no bot yet
//! maps/           the bundled map pool                     missing maps added, existing files kept
//! docs/           rules, ABI, SDK and participant docs     refreshed
//! .ibc/           SDK crates, C++ headers, VERSION marker  refreshed (kit-owned: do not edit)
//! .gitignore, AGENTS.md                                    only when missing
//! ```
//!
//! Re-running it after updating `ibc` moves the workspace to the new version without touching bots or
//! custom maps.

use crate::embedded::{self, KitFile};
use crate::game::{self, Template};
use crate::new::{self, Lang};
use crate::workspace;
use anyhow::{Context, Result};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

#[derive(clap::Args)]
pub struct InitArgs {
    /// Workspace directory (created if missing)
    #[arg(default_value = ".")]
    dir: PathBuf,
    /// Language of the starter bot written into an empty bots/
    #[arg(long, value_enum, default_value_t = Lang::Rust)]
    lang: Lang,
}

const STARTER: &str = "starter";
/// The platform's workspace templates (the game's are in its kit).
const TEMPLATES: &str = "apps/cli/templates/workspace";

/// Write `content` unless the file already holds it (keeps mtimes, and with them cargo's cache, quiet).
fn write_if_changed(path: &Path, content: &str) -> Result<bool> {
    if std::fs::read(path).ok().as_deref() == Some(content.as_bytes()) {
        return Ok(false);
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    std::fs::write(path, content).with_context(|| format!("writing {}", path.display()))?;
    Ok(true)
}

/// Delete files under `root/dir` that are not in `keep` (paths relative to `root`, `/`-separated):
/// whatever an older kit wrote there and this one does not.
fn prune(root: &Path, dir: &str, keep: &BTreeSet<String>) -> Result<()> {
    let at = root.join(dir);
    let Ok(entries) = std::fs::read_dir(&at) else {
        return Ok(());
    };
    for entry in entries {
        let entry = entry.with_context(|| format!("reading {}", at.display()))?;
        let rel = format!("{dir}/{}", entry.file_name().to_string_lossy());
        if entry.file_type()?.is_dir() {
            prune(root, &rel, keep)?;
            // Gone with the files it held; fails (and stays) when something is left in it.
            let _ = std::fs::remove_dir(entry.path());
        } else if !keep.contains(&rel) {
            std::fs::remove_file(entry.path())
                .with_context(|| format!("removing {}", entry.path().display()))?;
        }
    }
    Ok(())
}

/// `.ibc/`: the SDK crates, the headers, then the marker last (so an interrupted init still reads as stale).
fn write_sdk(root: &Path) -> Result<bool> {
    let files = game::sdk_files();
    let mut changed = false;
    for f in &files {
        changed |= write_if_changed(&root.join(&f.path), &f.content)?;
    }
    let keep: BTreeSet<String> = files.into_iter().map(|f| f.path).collect();
    for dir in game::SDK_DIRS {
        prune(root, dir, &keep)?;
    }
    changed |= write_if_changed(&root.join(embedded::MARKER), &embedded::marker())?;
    Ok(changed)
}

/// "docs/ and rules/": the top-level directories `files` are in.
fn top_dirs(files: &[KitFile]) -> String {
    let dirs: BTreeSet<&str> = files
        .iter()
        .filter_map(|f| f.path.split_once('/'))
        .map(|(d, _)| d)
        .collect();
    let mut dirs: Vec<String> = dirs.into_iter().map(|d| format!("{d}/")).collect();
    match dirs.pop() {
        Some(last) if !dirs.is_empty() => format!("{} and {last}", dirs.join(", ")),
        last => last.unwrap_or_default(),
    }
}

/// Add bundled maps that are missing; leave any existing file alone. Returns notes for the participant.
fn write_maps(root: &Path) -> Result<Vec<String>> {
    let mut notes = Vec::new();
    for (name, content) in game::maps() {
        let path = root.join("maps").join(name);
        match std::fs::read(&path) {
            Ok(bytes) if bytes != content.as_bytes() => notes.push(format!(
                "kept maps/{name} (it differs from the bundled one; delete it to get that)"
            )),
            Ok(_) => {}
            Err(_) => {
                write_if_changed(&path, content)?;
                notes.push(format!("added maps/{name}"));
            }
        }
    }
    Ok(notes)
}

/// Directory names under `root/bots`, sorted.
fn bots(root: &Path) -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(root.join("bots"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    out.sort();
    out
}

fn write_config(root: &Path, opponent: Option<&str>) -> Result<Option<String>> {
    let path = root.join(workspace::CONFIG);
    let version = env!("CARGO_PKG_VERSION");
    if path.exists() {
        return Ok(workspace::set_pin(root, version)?
            .map(|old| format!("moved the ibc.toml pin from {old} to {version}")));
    }
    let text = embedded::file(&format!("{TEMPLATES}/ibc.toml"))
        .replace("{{version}}", version)
        .replace(
            "{{opponent}}",
            &format!("bots/{}", opponent.unwrap_or(STARTER)),
        );
    let text = match game::default_map() {
        Some(map) => text.replace("{{map}}", &format!("maps/{map}")),
        // A game without maps: `ibc run` has no map to default to.
        None => text
            .lines()
            .filter(|l| !l.contains("{{map}}"))
            .map(|l| format!("{l}\n"))
            .collect(),
    };
    write_if_changed(&path, &text)?;
    Ok(Some("wrote ibc.toml".into()))
}

/// Make or refresh the workspace at `root`. Returns what it did, one line each.
pub fn init(root: &Path, lang: Lang) -> Result<Vec<String>> {
    std::fs::create_dir_all(root).with_context(|| format!("creating {}", root.display()))?;
    let mut notes = Vec::new();
    if write_sdk(root)? {
        notes.push(format!(
            "wrote .ibc/ (SDK for ibc {})",
            env!("CARGO_PKG_VERSION")
        ));
    }
    let docs = game::doc_files();
    let mut docs_changed = false;
    for doc in &docs {
        docs_changed |= write_if_changed(&root.join(&doc.path), &doc.content)?;
    }
    if docs_changed {
        notes.push(format!(
            "wrote {} (reference: refreshed by every `ibc init`)",
            top_dirs(&docs)
        ));
    }
    notes.extend(write_maps(root)?);
    if bots(root).is_empty() {
        new::create(root, STARTER, lang, Template::default())?;
        notes.push(format!("created bots/{STARTER}"));
    }
    notes.extend(write_config(root, bots(root).first().map(String::as_str))?);
    let platform = [(
        ".gitignore",
        embedded::file(&format!("{TEMPLATES}/gitignore")),
    )];
    for (name, content) in platform.into_iter().chain(game::starting_files()) {
        let path = root.join(name);
        if !path.exists() {
            write_if_changed(&path, content)?;
        }
    }
    Ok(notes)
}

pub fn run(args: InitArgs) -> Result<()> {
    let notes = init(&args.dir, args.lang)?;
    for note in &notes {
        println!("{note}");
    }
    if notes.is_empty() {
        println!("{} is up to date", args.dir.display());
    }
    if let Some(bot) = bots(&args.dir).first() {
        println!(
            "next: cd {} && ibc build bots/{bot} && ibc run bots/{bot}",
            args.dir.display()
        );
    }
    println!("guide: {}", game::GUIDE);
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// A fresh empty directory under the system temp dir (outside any workspace).
    pub fn temp_dir(tag: &str) -> PathBuf {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "ibc-cli-test-{}-{tag}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn read(path: &Path) -> String {
        std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    }

    /// The starter bot's files, as paths relative to the workspace.
    fn starter(lang: Lang) -> Vec<String> {
        game::bot_files(STARTER, lang, Template::default())
            .into_iter()
            .map(|(rel, _)| format!("bots/{STARTER}/{rel}"))
            .collect()
    }

    #[test]
    fn init_writes_the_workspace() {
        let root = temp_dir("init");
        init(&root, Lang::Rust).unwrap();
        let kit = game::sdk_files()
            .into_iter()
            .chain(game::doc_files())
            .map(|f| f.path);
        let maps = game::maps().map(|(name, _)| format!("maps/{name}"));
        let starting = game::starting_files().map(|(path, _)| path.to_string());
        let platform = ["ibc.toml", ".gitignore", embedded::MARKER].map(String::from);
        let written: Vec<String> = platform
            .into_iter()
            .chain(starting)
            .chain(kit)
            .chain(maps)
            .chain(starter(Lang::Rust))
            .collect();
        for want in &written {
            assert!(root.join(want).is_file(), "{want} missing");
        }
        assert_eq!(
            workspace::find(&root.join("bots/starter")),
            Some(std::path::absolute(&root).unwrap())
        );
        assert!(workspace::staleness(&root.join("bots/starter")).is_empty());
        let config = read(&root.join("ibc.toml"));
        assert!(config.contains(&format!("version = \"{}\"", env!("CARGO_PKG_VERSION"))));
        let map = game::default_map().expect("the kit has maps");
        assert!(
            config.contains(&format!("map = \"maps/{map}\""))
                && config.contains("opponent = \"bots/starter\"")
        );
        // Nothing the workspace builds from points back into the repo: every path dependency is a crate of
        // the workspace.
        let mut deps = 0;
        for manifest in written.iter().filter(|p| p.ends_with("Cargo.toml")) {
            let text = read(&root.join(manifest));
            let dir = root.join(manifest).parent().unwrap().to_path_buf();
            for dep in text
                .split("path = \"")
                .skip(1)
                .filter_map(|s| s.split('"').next())
            {
                assert!(
                    dir.join(dep).join("Cargo.toml").is_file(),
                    "{manifest}: {dep}"
                );
                deps += 1;
            }
        }
        assert!(deps > 0, "no manifest has a path dependency");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn reinit_keeps_user_files_and_refreshes_the_kit() {
        let root = temp_dir("reinit");
        init(&root, Lang::Cpp).unwrap();
        let user_bot = root.join(&starter(Lang::Cpp)[0]);
        assert!(user_bot.is_file());
        std::fs::write(&user_bot, "// mine\n").unwrap();
        let pool: Vec<&str> = game::maps().map(|(name, _)| name).collect();
        let (edited, removed) = (pool[0], pool[1]);
        std::fs::write(root.join("maps/custom-map"), "mine").unwrap();
        std::fs::write(root.join("maps").join(edited), "edited").unwrap();
        std::fs::remove_file(root.join("maps").join(removed)).unwrap();
        std::fs::write(root.join(".gitignore"), "mine\n").unwrap();
        let config = read(&root.join("ibc.toml"))
            .replace(env!("CARGO_PKG_VERSION"), "0.0.0")
            .replace("bots/starter", "bots/other");
        std::fs::write(root.join("ibc.toml"), &config).unwrap();
        // An old kit: a stale SDK file, a file this kit no longer has, a different marker.
        let sdk = game::sdk_files().pop().unwrap();
        let dir = game::SDK_DIRS[0];
        std::fs::write(root.join(&sdk.path), "old").unwrap();
        std::fs::write(root.join(dir).join("gone.rs"), "old").unwrap();
        std::fs::create_dir_all(root.join(dir).join("old")).unwrap();
        std::fs::write(root.join(dir).join("old/mod.rs"), "old").unwrap();
        std::fs::write(root.join(embedded::MARKER), "ibc 0.0.0\n").unwrap();
        assert_eq!(workspace::staleness(&root.join("bots/starter")).len(), 2);

        let notes = init(&root, Lang::Rust).unwrap();
        assert_eq!(read(&user_bot), "// mine\n");
        assert!(
            !root.join("bots/starter/Cargo.toml").exists(),
            "re-init must not add a bot when there is one"
        );
        assert_eq!(read(&root.join("maps/custom-map")), "mine");
        assert_eq!(read(&root.join("maps").join(edited)), "edited");
        assert!(root.join("maps").join(removed).is_file());
        assert_eq!(read(&root.join(".gitignore")), "mine\n");
        assert_eq!(read(&root.join(&sdk.path)), sdk.content);
        assert!(!root.join(dir).join("gone.rs").exists());
        assert!(!root.join(dir).join("old").exists());
        assert_eq!(read(&root.join(embedded::MARKER)), embedded::marker());
        assert_eq!(
            read(&root.join("ibc.toml")),
            config.replace("0.0.0", env!("CARGO_PKG_VERSION"))
        );
        assert!(workspace::staleness(&root.join("bots/starter")).is_empty());
        assert!(
            notes.iter().any(|n| *n == format!("added maps/{removed}")),
            "{notes:?}"
        );
        assert!(
            notes
                .iter()
                .any(|n| n.starts_with(&format!("kept maps/{edited}"))),
            "{notes:?}"
        );

        // A third run has nothing left to do.
        assert!(init(&root, Lang::Rust)
            .unwrap()
            .iter()
            .all(|n| n.starts_with("kept ")));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn new_bots_land_in_the_workspace() {
        use clap::ValueEnum;
        let root = temp_dir("new");
        init(&root, Lang::Rust).unwrap();
        for (i, &template) in Template::value_variants().iter().enumerate() {
            let name = format!("cbot{i}");
            let dir = new::create(&root, &name, Lang::Cpp, template).unwrap();
            for (rel, content) in game::bot_files(&name, Lang::Cpp, template) {
                assert_eq!(read(&dir.join(&rel)), content, "{template:?} {rel}");
            }
        }
        assert!(
            new::create(&root, "cbot0", Lang::Rust, Template::default()).is_err(),
            "must not overwrite a bot"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn names_the_top_directories() {
        let file = |path: &str| KitFile {
            path: path.into(),
            content: String::new(),
        };
        assert_eq!(
            top_dirs(&[file("docs/a.md"), file("rules/b.toml"), file("docs/c/d.md")]),
            "docs/ and rules/"
        );
        assert_eq!(top_dirs(&[file("docs/a.md")]), "docs/");
        assert_eq!(
            top_dirs(&[file("a/x"), file("b/x"), file("c/x")]),
            "a/, b/ and c/"
        );
    }
}
