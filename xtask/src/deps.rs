//! `cargo xtask deps`
//!
//! The dependency ratchet of the platform/game split. Platform crates (job dispatch, rating, replays, the
//! bot runner) are meant to serve any bot game, so none of them may depend on a game crate, nor on a
//! binding crate, which puts one game on the platform and so depends on both. Every workspace member must
//! appear in `SIDES`; one that does not is an error, so a new crate cannot slip past the check unclassified.
//!
//! The check reads the direct path dependencies of the workspace members as the manifests declare them
//! (`cargo metadata --no-deps`): the workspace's own crates, and the SDK and bots, which are path crates
//! outside it. An edge from a platform crate to a game or binding crate is a violation, and one to a path
//! crate on no side of the split is an error until it is classified. Normal and build dependencies are one
//! kind and dev-dependencies another, because a platform crate whose tests use the game is a lesser problem
//! than one whose library does, and the two are removed at different times.
//!
//! `KNOWN` lists the violations that still exist, exactly: an edge missing from it fails, and so does an
//! entry whose edge is gone. It may only shrink, and the one change this cannot catch is an entry added
//! together with its edge, so a line added to `KNOWN` in review is a regression.

use crate::util::{self, Args, Result};
use std::collections::BTreeSet;
use std::fmt;

use Side::{Binding, Game, Platform};

/// The side of the split each package is on, by package name. A listed package may be absent from the
/// workspace (not written yet, or already gone).
const SIDES: &[(&str, Side)] = &[
    ("ibc-game", Platform),
    ("ibc-rating", Platform),
    ("ibc-replay", Platform),
    ("ibc-runner", Platform),
    ("ibc-coordinator", Platform),
    ("ibc-worker", Platform),
    ("ibc-engine", Game),
    ("ibc-abi", Game),
    ("ibc-engine-wasm", Game),
    ("ibc-sim", Game),
    ("ibc-bench", Game),
    ("ibc-maptool", Game),
    ("ibc-combatviz", Game),
    ("ibc-cli", Binding),
    ("xtask", Binding),
];

/// The violations that still exist: (platform package, game or binding package, kind). Remove an entry
/// when its edge goes, or change its kind from normal to dev when only the tests still need the other
/// crate; never add one.
const KNOWN: &[(&str, &str, Kind)] = &[
    ("ibc-coordinator", "ibc-engine", Kind::Normal),
    ("ibc-replay", "ibc-engine", Kind::Normal),
    ("ibc-runner", "ibc-abi", Kind::Normal),
    ("ibc-runner", "ibc-engine", Kind::Normal),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    /// Game-agnostic; may depend on other platform crates only.
    Platform,
    /// This game: the engine, its bot ABI and the tools built on them.
    Game,
    /// Joins the two; may depend on both.
    Binding,
}

/// What a dependency edge is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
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

/// A direct path dependency of a workspace member.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Edge {
    from: String,
    to: String,
    kind: Kind,
}

impl Edge {
    fn new(from: &str, to: &str, kind: Kind) -> Edge {
        Edge {
            from: from.to_string(),
            to: to.to_string(),
            kind,
        }
    }

    fn with_kind(&self, kind: Kind) -> Edge {
        Edge {
            kind,
            ..self.clone()
        }
    }
}

impl fmt::Display for Edge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} -> {} ({})", self.from, self.to, self.kind)
    }
}

/// The workspace members by package name, and their path dependencies.
struct Workspace {
    members: Vec<String>,
    edges: BTreeSet<Edge>,
}

fn workspace() -> Result<Workspace> {
    // `--no-deps`: the declared edges are all this needs, and cargo then reads only the manifests.
    let text =
        util::capture(util::cargo().args(["metadata", "--no-deps", "--format-version", "1"]))?;
    let meta: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("cargo metadata: {e}"))?;
    workspace_from(&meta)
}

fn workspace_from(meta: &serde_json::Value) -> Result<Workspace> {
    let ids = meta["workspace_members"]
        .as_array()
        .ok_or("cargo metadata: no workspace_members")?;
    let packages: Vec<&serde_json::Value> = meta["packages"]
        .as_array()
        .ok_or("cargo metadata: no packages")?
        .iter()
        .filter(|p| ids.contains(&p["id"]))
        .collect();
    let mut members = Vec::new();
    for p in &packages {
        let name = p["name"]
            .as_str()
            .ok_or("cargo metadata: a package has no name")?;
        members.push(name.to_string());
    }
    let mut edges = BTreeSet::new();
    for (p, from) in packages.iter().zip(&members) {
        for d in p["dependencies"].as_array().into_iter().flatten() {
            // Registry and git crates are neither side. `name` is the package's own name even when the
            // dependency is renamed.
            let (Some(to), true) = (d["name"].as_str(), d["path"].is_string()) else {
                continue;
            };
            let kind = match d["kind"].as_str() {
                None | Some("build") => Kind::Normal,
                Some("dev") => Kind::Dev,
                Some(other) => {
                    return Err(format!(
                        "cargo metadata: {from} -> {to} has an unknown dependency kind {other:?}"
                    ))
                }
            };
            edges.insert(Edge::new(from, to, kind));
        }
    }
    Ok(Workspace { members, edges })
}

fn side(sides: &[(&str, Side)], name: &str) -> Option<Side> {
    sides.iter().find(|(n, _)| *n == name).map(|&(_, s)| s)
}

/// The edges from platform crates to game or binding crates. Unclassified crates go to `problems`.
fn violations(
    ws: &Workspace,
    sides: &[(&str, Side)],
    problems: &mut Vec<String>,
) -> BTreeSet<Edge> {
    for m in ws.members.iter().filter(|m| side(sides, m).is_none()) {
        problems.push(format!(
            "workspace member {m} is on no side of the split: classify this crate in SIDES"
        ));
    }
    let mut found = BTreeSet::new();
    for e in ws
        .edges
        .iter()
        .filter(|e| side(sides, &e.from) == Some(Platform))
    {
        match side(sides, &e.to) {
            Some(Platform) => {}
            Some(Game | Binding) => {
                found.insert(e.clone());
            }
            // An unclassified member is reported above, once.
            None if ws.members.contains(&e.to) => {}
            None => problems.push(format!(
                "{e}: {} is a path crate outside the workspace on no side of the split: classify it in SIDES",
                e.to
            )),
        }
    }
    found
}

/// Compare the workspace with the tables. Ok holds the known violations that remain, sorted; Err holds
/// every problem found, one message each.
fn ratchet(
    ws: &Workspace,
    sides: &[(&str, Side)],
    known: &[(&str, &str, Kind)],
) -> std::result::Result<Vec<Edge>, Vec<String>> {
    let mut problems = Vec::new();
    let found = violations(ws, sides, &mut problems);
    let listed: BTreeSet<Edge> = known.iter().map(|&(f, t, k)| Edge::new(f, t, k)).collect();
    // A normal edge that became a dev edge is progress: one message, which says to change the entry.
    let downgraded = |e: &Edge| {
        let (normal, dev) = (e.with_kind(Kind::Normal), e.with_kind(Kind::Dev));
        listed.contains(&normal)
            && !found.contains(&normal)
            && found.contains(&dev)
            && !listed.contains(&dev)
    };
    for e in found.difference(&listed) {
        problems.push(if downgraded(e) {
            format!("{} -> {} is dev-only now: change its kind in KNOWN from normal to dev", e.from, e.to)
        } else {
            format!("new violation {e}: a platform crate may depend on platform crates only, and KNOWN only shrinks")
        });
    }
    for e in listed.difference(&found).filter(|e| !downgraded(e)) {
        problems.push(format!(
            "stale entry {e} in KNOWN: remove this entry, the violation is gone"
        ));
    }
    if problems.is_empty() {
        Ok(found.into_iter().collect())
    } else {
        Err(problems)
    }
}

pub fn main(args: &[String]) -> Result<()> {
    if let Some(extra) = Args::new(args).rest()?.first() {
        return Err(format!(
            "deps: unexpected argument {extra:?} (usage: cargo xtask deps)"
        ));
    }
    let remaining = ratchet(&workspace()?, SIDES, KNOWN).map_err(|problems| {
        format!(
            "deps: {} problem(s) with the platform/game split (tables in xtask/src/deps.rs):\n  {}",
            problems.len(),
            problems.join("\n  ")
        )
    })?;
    if remaining.is_empty() {
        println!("deps OK: platform crates depend on platform crates only");
    } else {
        println!(
            "deps OK: {} known violation(s) of the platform/game split remain:",
            remaining.len()
        );
        for e in &remaining {
            println!("  {e}");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use Kind::{Dev, Normal};

    const TEST_SIDES: &[(&str, Side)] = &[
        ("p", Platform),
        ("q", Platform),
        ("g", Game),
        ("h", Game),
        ("b", Binding),
        ("absent", Platform),
    ];

    fn ws(members: &[&str], edges: &[(&str, &str, Kind)]) -> Workspace {
        Workspace {
            members: members.iter().map(|m| m.to_string()).collect(),
            edges: edges.iter().map(|&(f, t, k)| Edge::new(f, t, k)).collect(),
        }
    }

    /// Every edge that is not a violation, plus one that is.
    fn sample() -> Workspace {
        ws(
            &["p", "q", "g", "h", "b"],
            &[
                ("p", "g", Normal),
                ("p", "q", Normal),
                ("q", "p", Dev),
                ("g", "p", Normal),
                ("g", "h", Normal),
                ("g", "a-bot", Normal),
                ("b", "g", Normal),
                ("b", "p", Dev),
            ],
        )
    }

    fn problems(ws: &Workspace, known: &[(&str, &str, Kind)]) -> Vec<String> {
        ratchet(ws, TEST_SIDES, known).expect_err("the ratchet should fail")
    }

    #[test]
    fn an_exact_match_passes_and_returns_the_known_violations() {
        let remaining = ratchet(&sample(), TEST_SIDES, &[("p", "g", Normal)]).unwrap();
        assert_eq!(remaining, [Edge::new("p", "g", Normal)]);
        let clean = ws(&["p", "g"], &[("g", "p", Normal)]);
        assert!(ratchet(&clean, TEST_SIDES, &[]).unwrap().is_empty());
    }

    #[test]
    fn a_new_edge_fails_and_names_it() {
        let got = problems(&sample(), &[]);
        assert_eq!(got.len(), 1, "{got:?}");
        assert!(got[0].contains("new violation p -> g (normal)"), "{got:?}");
        // Through a binding crate the platform reaches the game as well.
        let mut via_binding = sample();
        via_binding.edges.insert(Edge::new("q", "b", Dev));
        let got = problems(&via_binding, &[("p", "g", Normal)]);
        assert_eq!(got.len(), 1, "{got:?}");
        assert!(got[0].contains("new violation q -> b (dev)"), "{got:?}");
    }

    #[test]
    fn the_kinds_are_tracked_separately() {
        let mut both = sample();
        both.edges.insert(Edge::new("p", "g", Dev));
        let got = problems(&both, &[("p", "g", Normal)]);
        assert_eq!(got.len(), 1, "{got:?}");
        assert!(got[0].contains("new violation p -> g (dev)"), "{got:?}");
        let got = problems(&sample(), &[("p", "g", Dev)]);
        assert_eq!(got.len(), 2, "{got:?}");
    }

    #[test]
    fn a_normal_edge_that_became_dev_asks_for_the_entry_to_change() {
        let dev_only = ws(&["p", "g"], &[("p", "g", Dev)]);
        let got = problems(&dev_only, &[("p", "g", Normal)]);
        assert_eq!(got.len(), 1, "{got:?}");
        assert!(got[0].contains("p -> g is dev-only now"), "{got:?}");
        assert!(ratchet(&dev_only, TEST_SIDES, &[("p", "g", Dev)]).is_ok());
    }

    #[test]
    fn a_stale_entry_fails() {
        let got = problems(&sample(), &[("p", "g", Normal), ("q", "h", Dev)]);
        assert_eq!(got.len(), 1, "{got:?}");
        assert!(got[0].contains("stale entry q -> h (dev)"), "{got:?}");
        assert!(got[0].contains("remove this entry, the violation is gone"));
        // An entry for a package that is not in the workspace is stale too.
        let got = problems(&sample(), &[("p", "g", Normal), ("absent", "g", Normal)]);
        assert!(
            got[0].contains("stale entry absent -> g (normal)"),
            "{got:?}"
        );
    }

    #[test]
    fn an_unclassified_member_fails() {
        let mut new_crate = sample();
        new_crate.members.push("x".to_string());
        new_crate.edges.insert(Edge::new("x", "g", Normal));
        new_crate.edges.insert(Edge::new("p", "x", Normal));
        let got = problems(&new_crate, &[("p", "g", Normal)]);
        assert_eq!(got.len(), 1, "{got:?}");
        assert!(got[0].contains("member x"), "{got:?}");
        assert!(got[0].contains("classify this crate"), "{got:?}");
    }

    #[test]
    fn a_platform_crate_on_an_unclassified_path_crate_fails() {
        let mut sdk = sample();
        sdk.edges.insert(Edge::new("p", "a-bot", Normal));
        let got = problems(&sdk, &[("p", "g", Normal)]);
        assert_eq!(got.len(), 1, "{got:?}");
        assert!(got[0].contains("p -> a-bot (normal)"), "{got:?}");
        assert!(got[0].contains("classify it"), "{got:?}");
    }

    #[test]
    fn path_edges_are_read_from_metadata_with_their_kind() {
        let dep = |name: &str, kind: serde_json::Value, path: Option<&str>| serde_json::json!({"name": name, "kind": kind, "path": path});
        let null = serde_json::Value::Null;
        let meta = serde_json::json!({
            "workspace_members": ["id-p", "id-g"],
            "packages": [
                {"id": "id-p", "name": "p", "dependencies": [
                    dep("g", null.clone(), Some("/w/crates/g")),
                    dep("g", "dev".into(), Some("/w/crates/g")),
                    dep("serde", null.clone(), None),
                ]},
                {"id": "id-g", "name": "g", "dependencies": [
                    dep("p", "build".into(), Some("/w/crates/p")),
                    dep("a-bot", null.clone(), Some("/w/bots/a")),
                ]},
                {"id": "id-other", "name": "other", "dependencies": [dep("g", null, Some("/w/crates/g"))]},
            ],
        });
        let got = workspace_from(&meta).unwrap();
        assert_eq!(got.members, ["p", "g"]);
        let want = ws(
            &[],
            &[
                ("g", "a-bot", Normal),
                ("g", "p", Normal),
                ("p", "g", Normal),
                ("p", "g", Dev),
            ],
        );
        assert_eq!(got.edges, want.edges);
        let mut odd = meta.clone();
        odd["packages"][1]["dependencies"][0]["kind"] = "weird".into();
        assert!(workspace_from(&odd).is_err());
    }

    #[test]
    fn the_real_tables_are_consistent() {
        let names: BTreeSet<&str> = SIDES.iter().map(|&(n, _)| n).collect();
        assert_eq!(names.len(), SIDES.len(), "a package is in SIDES twice");
        let entries: BTreeSet<_> = KNOWN.iter().collect();
        assert_eq!(entries.len(), KNOWN.len(), "an entry is in KNOWN twice");
        for &(from, to, kind) in KNOWN {
            let (from_side, to_side) = (side(SIDES, from), side(SIDES, to));
            assert_eq!(from_side, Some(Platform), "{from} -> {to} ({kind})");
            assert!(
                matches!(to_side, Some(Game | Binding)),
                "{from} -> {to} ({kind})"
            );
        }
    }
}
