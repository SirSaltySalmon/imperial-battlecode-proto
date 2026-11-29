//! `cargo xtask deps`
//!
//! The rule of the platform/game split, by directory. Every workspace member is on the side of the split its
//! manifest's directory names: `platform/` holds the platform (job dispatch, rating, replays, the bot runner,
//! the test game), `game/` the game (its engine, bot ABI and the tools built on them), and `apps/` and
//! `xtask` the binding crates, which put the game on the platform and so may depend on both. A member
//! anywhere else is an error, so a new crate cannot slip past the check unclassified.
//!
//! Platform crates are meant to serve any bot game, so every path dependency of a platform crate must be a
//! platform crate: an edge from one to anything outside `platform/` (a game or binding crate, or a path
//! crate such as the SDK or a bot) fails, whether it is a normal, build or dev dependency. The check reads
//! the direct dependencies as the manifests declare them (`cargo metadata --no-deps`), so it builds nothing.

use crate::util::{self, Args, Result};
use std::fmt;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    /// Game-agnostic; may depend on other platform crates only.
    Platform,
    /// The game: the engine, its bot ABI and the tools built on them.
    Game,
    /// Joins the two; may depend on both.
    Binding,
}

impl Side {
    /// The side of a crate whose directory is `dir`, relative to the workspace root and `/`-separated.
    fn of(dir: &str) -> Option<Side> {
        match dir.split('/').next() {
            Some("platform") => Some(Side::Platform),
            Some("game") => Some(Side::Game),
            Some("apps") => Some(Side::Binding),
            _ if dir == "xtask" => Some(Side::Binding),
            _ => None,
        }
    }
}

/// What a dependency edge is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// `[dependencies]` or `[build-dependencies]`: the crate itself needs the other one.
    Normal,
    /// `[dev-dependencies]`: only its tests, examples and benches do.
    Dev,
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Kind::Normal => "normal",
            Kind::Dev => "dev",
        })
    }
}

/// A workspace member: its package name and its directory, relative to the workspace root.
#[derive(Debug, PartialEq, Eq)]
struct Member {
    name: String,
    dir: String,
}

/// A direct path dependency of a workspace member, with the directory of the crate depended on (relative
/// to the workspace root, or as cargo gives it when it is outside).
#[derive(Debug, PartialEq, Eq)]
struct Edge {
    from: String,
    to: String,
    to_dir: String,
    kind: Kind,
}

impl fmt::Display for Edge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} -> {} ({})", self.from, self.to, self.kind)
    }
}

struct Workspace {
    members: Vec<Member>,
    edges: Vec<Edge>,
}

fn workspace() -> Result<Workspace> {
    // `--no-deps`: the declared edges are all this needs, and cargo then reads only the manifests.
    let text =
        util::capture(util::cargo().args(["metadata", "--no-deps", "--format-version", "1"]))?;
    let meta: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("cargo metadata: {e}"))?;
    workspace_from(&meta)
}

/// `path` relative to `root`, `/`-separated; `path` itself when it is not under `root`.
fn relative(root: &Path, path: &Path) -> String {
    match path.strip_prefix(root) {
        Ok(rel) => rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/"),
        Err(_) => path.display().to_string(),
    }
}

fn workspace_from(meta: &serde_json::Value) -> Result<Workspace> {
    let root = Path::new(
        meta["workspace_root"]
            .as_str()
            .ok_or("cargo metadata: no workspace_root")?,
    );
    let ids = meta["workspace_members"]
        .as_array()
        .ok_or("cargo metadata: no workspace_members")?;
    let packages = meta["packages"]
        .as_array()
        .ok_or("cargo metadata: no packages")?
        .iter()
        .filter(|p| ids.contains(&p["id"]));
    let (mut members, mut edges) = (Vec::new(), Vec::new());
    for p in packages {
        let name = p["name"]
            .as_str()
            .ok_or("cargo metadata: a package has no name")?;
        let manifest = p["manifest_path"]
            .as_str()
            .ok_or_else(|| format!("cargo metadata: {name} has no manifest_path"))?;
        let dir = Path::new(manifest)
            .parent()
            .ok_or_else(|| format!("cargo metadata: {name}: bad manifest_path {manifest:?}"))?;
        members.push(Member {
            name: name.to_string(),
            dir: relative(root, dir),
        });
        for d in p["dependencies"].as_array().into_iter().flatten() {
            // Registry and git crates are on neither side. `name` is the package's own name even when the
            // dependency is renamed.
            let (Some(to), Some(path)) = (d["name"].as_str(), d["path"].as_str()) else {
                continue;
            };
            let kind = match d["kind"].as_str() {
                None | Some("build") => Kind::Normal,
                Some("dev") => Kind::Dev,
                Some(other) => {
                    return Err(format!(
                        "cargo metadata: {name} -> {to} has an unknown dependency kind {other:?}"
                    ))
                }
            };
            edges.push(Edge {
                from: name.to_string(),
                to: to.to_string(),
                to_dir: relative(root, Path::new(path)),
                kind,
            });
        }
    }
    Ok(Workspace { members, edges })
}

/// Every break of the rule, one message each: members in no side's directory, and path dependencies of
/// platform crates on crates outside `platform/`.
fn problems(ws: &Workspace) -> Vec<String> {
    let mut problems = Vec::new();
    for m in ws.members.iter().filter(|m| Side::of(&m.dir).is_none()) {
        problems.push(format!(
            "workspace member {} is in {}/, on no side of the split: put it under platform/, game/ or apps/",
            m.name, m.dir
        ));
    }
    let platform = |name: &str| {
        ws.members
            .iter()
            .any(|m| m.name == name && Side::of(&m.dir) == Some(Side::Platform))
    };
    for e in ws.edges.iter().filter(|e| platform(&e.from)) {
        if Side::of(&e.to_dir) != Some(Side::Platform) {
            problems.push(format!(
                "{e}: {} is in {}/, and a platform crate may depend on crates under platform/ only",
                e.to, e.to_dir
            ));
        }
    }
    problems
}

pub fn main(args: &[String]) -> Result<()> {
    if let Some(extra) = Args::new(args).rest()?.first() {
        return Err(format!(
            "deps: unexpected argument {extra:?} (usage: cargo xtask deps)"
        ));
    }
    let ws = workspace()?;
    let problems = problems(&ws);
    if !problems.is_empty() {
        return Err(format!(
            "deps: {} problem(s) with the platform/game split (the rule is in xtask/src/deps.rs):\n  {}",
            problems.len(),
            problems.join("\n  ")
        ));
    }
    let count = |side| {
        ws.members
            .iter()
            .filter(|m| Side::of(&m.dir) == Some(side))
            .count()
    };
    println!(
        "deps OK: {} platform, {} game and {} binding crates; platform crates depend on platform crates only",
        count(Side::Platform),
        count(Side::Game),
        count(Side::Binding)
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use Kind::{Dev, Normal};

    fn ws(members: &[(&str, &str)], edges: &[(&str, &str, &str, Kind)]) -> Workspace {
        Workspace {
            members: members
                .iter()
                .map(|&(name, dir)| Member {
                    name: name.to_string(),
                    dir: dir.to_string(),
                })
                .collect(),
            edges: edges
                .iter()
                .map(|&(from, to, to_dir, kind)| Edge {
                    from: from.to_string(),
                    to: to.to_string(),
                    to_dir: to_dir.to_string(),
                    kind,
                })
                .collect(),
        }
    }

    const MEMBERS: &[(&str, &str)] = &[
        ("p", "platform/p"),
        ("q", "platform/q"),
        ("g", "game/g"),
        ("b", "apps/b"),
        ("xtask", "xtask"),
    ];

    /// Every edge the rule allows.
    fn allowed() -> Workspace {
        ws(
            MEMBERS,
            &[
                ("p", "q", "platform/q", Normal),
                ("q", "p", "platform/p", Dev),
                ("g", "p", "platform/p", Normal),
                ("g", "a-bot", "bots/a", Normal),
                ("b", "g", "game/g", Normal),
                ("b", "p", "platform/p", Dev),
                ("xtask", "g", "game/g", Normal),
            ],
        )
    }

    #[test]
    fn the_sides_are_the_directories() {
        assert_eq!(Side::of("platform/coordinator"), Some(Side::Platform));
        assert_eq!(Side::of("game/engine"), Some(Side::Game));
        assert_eq!(Side::of("apps/cli"), Some(Side::Binding));
        assert_eq!(Side::of("xtask"), Some(Side::Binding));
        for elsewhere in [
            "xtask/sub",
            "sdk/rust",
            "bots/rusher",
            "tools/cli",
            "",
            "platformer/x",
        ] {
            assert_eq!(Side::of(elsewhere), None, "{elsewhere:?}");
        }
    }

    #[test]
    fn platform_crates_on_platform_crates_pass() {
        assert_eq!(problems(&allowed()), Vec::<String>::new());
    }

    #[test]
    fn a_platform_crate_on_anything_outside_platform_fails_whatever_the_kind() {
        for (to, to_dir) in [
            ("g", "game/g"),
            ("b", "apps/b"),
            ("xtask", "xtask"),
            ("ibc", "sdk/rust"),
        ] {
            for kind in [Normal, Dev] {
                let mut w = allowed();
                w.edges.push(Edge {
                    from: "q".to_string(),
                    to: to.to_string(),
                    to_dir: to_dir.to_string(),
                    kind,
                });
                let got = problems(&w);
                assert_eq!(got.len(), 1, "{got:?}");
                assert!(
                    got[0].starts_with(&format!("q -> {to} ({kind}): {to} is in {to_dir}/")),
                    "{got:?}"
                );
                assert!(got[0].contains("under platform/ only"), "{got:?}");
            }
        }
    }

    #[test]
    fn a_member_outside_the_three_directories_fails() {
        let mut w = allowed();
        w.members.push(Member {
            name: "x".to_string(),
            dir: "tools/x".to_string(),
        });
        let got = problems(&w);
        assert_eq!(got.len(), 1, "{got:?}");
        assert!(got[0].contains("member x is in tools/x/"), "{got:?}");
    }

    #[test]
    fn members_and_path_edges_are_read_from_metadata() {
        let dep = |name: &str, kind: serde_json::Value, path: Option<&str>| serde_json::json!({"name": name, "kind": kind, "path": path});
        let null = serde_json::Value::Null;
        let meta = serde_json::json!({
            "workspace_root": "/w",
            "workspace_members": ["id-p", "id-g"],
            "packages": [
                {"id": "id-p", "name": "p", "manifest_path": "/w/platform/p/Cargo.toml", "dependencies": [
                    dep("g", null.clone(), Some("/w/game/g")),
                    dep("g", "dev".into(), Some("/w/game/g")),
                    dep("serde", null.clone(), None),
                ]},
                {"id": "id-g", "name": "g", "manifest_path": "/w/game/g/Cargo.toml", "dependencies": [
                    dep("p", "build".into(), Some("/w/platform/p")),
                    dep("a-bot", null.clone(), Some("/elsewhere/a")),
                ]},
                {"id": "id-other", "name": "other", "manifest_path": "/w/other/Cargo.toml",
                 "dependencies": [dep("g", null, Some("/w/game/g"))]},
            ],
        });
        let got = workspace_from(&meta).unwrap();
        assert_eq!(
            got.members,
            ws(&[("p", "platform/p"), ("g", "game/g")], &[]).members
        );
        let want = ws(
            &[],
            &[
                ("p", "g", "game/g", Normal),
                ("p", "g", "game/g", Dev),
                ("g", "p", "platform/p", Normal),
                ("g", "a-bot", "/elsewhere/a", Normal),
            ],
        );
        assert_eq!(got.edges, want.edges);
        assert_eq!(problems(&got).len(), 2);
        let mut odd = meta.clone();
        odd["packages"][1]["dependencies"][0]["kind"] = "weird".into();
        assert!(workspace_from(&odd).is_err());
    }
}
