//! The shooter's participant kit, made from the files `participant_kit_files.rs` lists: what `ibc init`
//! writes into a workspace (the SDK crates and headers under `.ibc/`, the docs and rules, the map pool) and
//! the bots `ibc new` renders. (Not to be confused with the kit a unit drafts, `play`'s `--kit`.)

use crate::embedded::{file, under, KitFile};
use crate::new::Lang;
use clap::ValueEnum;

/// Where the vendored SDK lives in a workspace.
const SDK_DIR: &str = ".ibc/sdk";
const INCLUDE_DIR: &str = ".ibc/include";
/// The directories `sdk_files` writes into; `ibc init` leaves nothing else in them.
pub const SDK_DIRS: [&str; 2] = [SDK_DIR, INCLUDE_DIR];
/// The map `ibc run` in a new workspace and `ibc play` default to.
pub const DEFAULT_MAP: &str = "crossfire.ibcmap";
/// The file extension of a map.
pub const MAP_EXT: &str = "ibcmap";
/// The participant guide `ibc init` points to.
pub const GUIDE: &str = "docs/PARTICIPANTS.md";
/// The SDK's crate names (with `-` read as `_`): no bot may take one.
pub const SDK_CRATES: &[&str] = &["ibc", "ibc_abi"];
const TEMPLATES: &str = "crates/cli/src/game/templates";

/// Text replacements applied to a file on its way into a workspace. Each one must apply (a test checks),
/// so a moved line in the source shows up as a failing test rather than a broken kit.
const FIXUPS: &[(&str, &str, &str)] = &[
    // The SDK crate depends on the ABI crate by path; in a workspace it sits next to it.
    ("sdk/rust/Cargo.toml", "\"../../crates/abi\"", "\"../abi\""),
    // Quickstarts written for the repo layout.
    (
        "sdk/rust/README.md",
        "\"../../sdk/rust\"",
        "\"../../.ibc/sdk/rust\"",
    ),
    (
        "docs/ABI.md",
        "(../crates/abi/src/lib.rs)",
        "(../.ibc/sdk/abi/src/lib.rs)",
    ),
];

fn fixed(src: &str) -> String {
    FIXUPS
        .iter()
        .filter(|(p, _, _)| *p == src)
        .fold(file(src).to_string(), |text, (_, from, to)| {
            text.replace(from, to)
        })
}

/// The ABI crate's manifest inherits from the repo workspace; a vendored copy states the values itself and
/// is its own workspace, so cargo never goes looking for a parent one.
fn standalone_abi_manifest() -> String {
    let edition = file("sdk/rust/Cargo.toml")
        .lines()
        .find(|l| l.starts_with("edition"))
        .expect("sdk/rust/Cargo.toml states its edition")
        .to_string();
    let mut out = String::new();
    for line in file("crates/abi/Cargo.toml").lines() {
        let line = match line.split_once(".workspace = true") {
            Some(("version", _)) => format!("version = \"{}\"", env!("CARGO_PKG_VERSION")),
            Some(("license", _)) => format!("license = \"{}\"", env!("CARGO_PKG_LICENSE")),
            Some(("edition", _)) => edition.clone(),
            _ => line.to_string(),
        };
        out.push_str(&line);
        out.push('\n');
    }
    out.push_str("\n[workspace]\n");
    out
}

/// The C++ SDK headers, as (file name, content): `ibc build` writes them into a C++ bot's `.ibc/include`.
pub fn cpp_headers() -> impl Iterator<Item = (&'static str, &'static str)> {
    under("sdk/cpp").filter(|(r, _)| r.ends_with(".h"))
}

/// Everything `ibc init` writes under `.ibc/` except the marker: the Rust SDK and ABI crates, the C++ headers.
pub fn sdk_files() -> Vec<KitFile> {
    let mut out = Vec::new();
    for (rel, _) in under("sdk/rust").filter(|(r, _)| *r == "Cargo.toml" || r.starts_with("src/")) {
        out.push(KitFile {
            path: format!("{SDK_DIR}/rust/{rel}"),
            content: fixed(&format!("sdk/rust/{rel}")),
        });
    }
    for (rel, content) in under("crates/abi").filter(|(r, _)| r.starts_with("src/")) {
        out.push(KitFile {
            path: format!("{SDK_DIR}/abi/{rel}"),
            content: content.to_string(),
        });
    }
    out.push(KitFile {
        path: format!("{SDK_DIR}/abi/Cargo.toml"),
        content: standalone_abi_manifest(),
    });
    for (rel, content) in cpp_headers() {
        out.push(KitFile {
            path: format!("{INCLUDE_DIR}/{rel}"),
            content: content.to_string(),
        });
    }
    out
}

/// The reference files `ibc init` refreshes: the participant docs under `docs/`, and the ruleset of this
/// patch under `rules/` (the docs link to it; the engine uses its built-in copy, so editing it changes nothing).
pub fn doc_files() -> Vec<KitFile> {
    let mut out: Vec<KitFile> = under("docs")
        .map(|(rel, _)| KitFile {
            path: format!("docs/{rel}"),
            content: fixed(&format!("docs/{rel}")),
        })
        .collect();
    out.push(KitFile {
        path: "docs/SDK-RUST.md".into(),
        content: fixed("sdk/rust/README.md"),
    });
    out.push(KitFile {
        path: "docs/SDK-CPP.md".into(),
        content: file("sdk/cpp/README.md").to_string(),
    });
    out.extend(under("rules").map(|(rel, content)| KitFile {
        path: format!("rules/{rel}"),
        content: content.to_string(),
    }));
    out
}

/// The bundled map pool, as (file name, content).
pub fn maps() -> impl Iterator<Item = (&'static str, &'static str)> {
    under("maps")
}

/// The map a new workspace's `ibc run` defaults to: `DEFAULT_MAP` if the pool has it, else the pool's first.
pub fn default_map() -> Option<&'static str> {
    maps()
        .find(|(n, _)| *n == DEFAULT_MAP)
        .or_else(|| maps().next())
        .map(|(n, _)| n)
}

/// Files a new workspace gets beside the platform's, written only when missing, as (path, content).
pub fn starting_files() -> [(&'static str, &'static str); 1] {
    [("AGENTS.md", file(&format!("{TEMPLATES}/AGENTS.md")))]
}

/// What `ibc new --template` makes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
pub enum Template {
    /// A small bot to grow from: buys, walks to a site, shoots, plants and defuses
    #[default]
    Starter,
    /// A complete reference bot (rusher for Rust, cpp-starter for C++)
    Example,
}

/// The opponent and map in the C++ example's "Build and run" line; `ibc run` takes both from ibc.toml.
const EXAMPLE_CPP_OPPONENT: &str = " bots/rusher --map maps/tunnels.ibcmap";

fn fill(text: &str, vars: &[(&str, &str)]) -> String {
    vars.iter().fold(text.to_string(), |t, (k, v)| {
        t.replace(&format!("{{{{{k}}}}}"), v)
    })
}

/// The files of a new bot called `name`, as (path relative to the bot directory, content). `starter` is
/// a small bot to grow from (`templates/`); `example` is a complete reference bot (`rusher` for Rust,
/// `cpp-starter` for C++), taken from the repo's own bots so it never drifts from them.
pub fn bot_files(name: &str, lang: Lang, template: Template) -> Vec<(String, String)> {
    let krate = name.replace('-', "_");
    let tpl = |path: &str| file(&format!("{TEMPLATES}/{path}"));
    match lang {
        Lang::Rust => {
            let (lib, ty) = match template {
                Template::Starter => (tpl("rust/starter.rs"), "Player"),
                Template::Example => (file("bots/rusher/src/lib.rs"), "Rusher"),
            };
            let vars = [("name", name), ("crate", krate.as_str()), ("type", ty)];
            vec![
                ("Cargo.toml".into(), fill(tpl("rust/Cargo.toml"), &vars)),
                ("src/lib.rs".into(), fill(lib, &vars)),
                ("src/main.rs".into(), fill(tpl("rust/main.rs"), &vars)),
            ]
        }
        Lang::Cpp => {
            let main = match template {
                Template::Starter => fill(
                    tpl("cpp/starter.cpp"),
                    &[("name", name), ("type", "Player")],
                ),
                // Its header names its own directory and a repo opponent the workspace does not have.
                Template::Example => file("bots/cpp-starter/src/main.cpp")
                    .replace(EXAMPLE_CPP_OPPONENT, "")
                    .replace("cpp-starter", name),
            };
            vec![
                ("src/main.cpp".into(), main),
                (
                    "compile_flags.txt".into(),
                    tpl("cpp/compile_flags.txt").to_string(),
                ),
            ]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_fixup_applies() {
        for (src, from, to) in FIXUPS {
            assert!(
                file(src).contains(from),
                "{src} no longer contains {from:?}: update FIXUPS"
            );
            assert!(!fixed(src).contains(from) && fixed(src).contains(to));
        }
    }

    #[test]
    fn vendored_manifests_point_inside_the_kit() {
        let files = sdk_files();
        let manifest = |p: &str| &files.iter().find(|f| f.path == p).unwrap().content;
        let sdk = manifest(".ibc/sdk/rust/Cargo.toml");
        assert!(sdk.contains("path = \"../abi\"") && !sdk.contains("crates/abi"));
        let abi = manifest(".ibc/sdk/abi/Cargo.toml");
        let parsed: toml::Table = toml::from_str(abi).expect("vendored abi manifest parses");
        assert!(!abi.contains("workspace = true"), "{abi}");
        assert_eq!(parsed["package"]["name"].as_str(), Some("ibc-abi"));
        assert_eq!(
            parsed["package"]["version"].as_str(),
            Some(env!("CARGO_PKG_VERSION"))
        );
        assert!(parsed.contains_key("workspace"));
        for want in [
            ".ibc/sdk/rust/src/lib.rs",
            ".ibc/sdk/abi/src/lib.rs",
            ".ibc/include/ibc.h",
            ".ibc/include/ibc_abi.h",
        ] {
            assert!(files.iter().any(|f| f.path == want), "{want} missing");
        }
        assert!(files.iter().all(|f| SDK_DIRS
            .iter()
            .any(|d| f.path.starts_with(&format!("{d}/")))));
    }

    #[test]
    fn kit_has_maps_and_docs() {
        assert_eq!(starting_files().map(|(path, _)| path), ["AGENTS.md"]);
        assert_eq!(default_map(), Some(DEFAULT_MAP));
        assert!(maps().any(|(name, _)| name == "tunnels.ibcmap"));
        assert!(maps().all(|(name, _)| name.ends_with(&format!(".{MAP_EXT}"))));
        let docs = doc_files();
        for want in [
            "docs/RULES.md",
            "docs/ABI.md",
            GUIDE,
            "docs/SDK-RUST.md",
            "docs/SDK-CPP.md",
        ] {
            assert!(
                docs.iter().any(|d| d.path == want),
                "{want} missing from the kit"
            );
        }
        assert!(docs.iter().any(|d| d.path.starts_with("docs/rules/")));
        assert!(docs.iter().any(|d| d.path == "rules/economy.toml"));
    }

    #[test]
    fn every_template_renders_completely() {
        for lang in [Lang::Rust, Lang::Cpp] {
            for template in [Template::Starter, Template::Example] {
                let files = bot_files("my-bot", lang, template);
                for (path, content) in &files {
                    assert!(
                        !content.contains("{{"),
                        "{lang:?}/{template:?} {path} has an unfilled placeholder"
                    );
                }
                let names: Vec<_> = files.iter().map(|(p, _)| p.as_str()).collect();
                match lang {
                    Lang::Rust => {
                        assert_eq!(names, ["Cargo.toml", "src/lib.rs", "src/main.rs"]);
                        let manifest: toml::Table = toml::from_str(&files[0].1).unwrap();
                        assert_eq!(manifest["package"]["name"].as_str(), Some("my-bot"));
                        let dep = manifest["dependencies"]["ibc"]["path"].as_str();
                        assert_eq!(dep, Some("../../.ibc/sdk/rust"));
                        assert!(files[2].1.contains("ibc::bot!(my_bot::"));
                    }
                    Lang::Cpp => {
                        assert!(names.contains(&"src/main.cpp"));
                        assert!(files[0].1.contains("IBC_BOT("));
                        assert!(!files[0].1.contains("bots/rusher"));
                        assert!(!files[0].1.contains("cpp-starter"));
                    }
                }
            }
        }
    }
}
