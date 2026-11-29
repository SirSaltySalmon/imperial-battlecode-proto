//! The participant kit inside the binary (packed by `build.rs`): the files `ibc init` writes into a
//! workspace and the templates `ibc new` renders, which the game turns into a kit (`game::sdk_files` and
//! the rest). Because the files are compiled in, a workspace's SDK always matches the engine and ABI of the
//! `ibc` that wrote it.

use crate::game::{self, TheGame};
use ibc_replay::Game;
use sha2::{Digest, Sha256};

include!(concat!(env!("OUT_DIR"), "/kit_files.rs"));

/// The embedded file at `path` (relative to the repo root). Every caller names a path `build.rs` packs,
/// so a miss is a bug in this binary.
pub fn file(path: &str) -> &'static str {
    match FILES.binary_search_by(|(p, _)| p.cmp(&path)) {
        Ok(i) => FILES[i].1,
        Err(_) => panic!("{path} is not embedded in this ibc (see crates/cli/build.rs)"),
    }
}

/// Embedded files under `dir/`, as (path relative to `dir`, content), sorted.
pub fn under(dir: &str) -> impl Iterator<Item = (&'static str, &'static str)> + '_ {
    FILES
        .iter()
        .filter_map(move |(p, c)| p.strip_prefix(dir)?.strip_prefix('/').map(|rel| (rel, *c)))
}

/// A file `ibc init` owns: written on every init, never edited by the participant.
pub struct KitFile {
    /// Relative to the workspace root, `/`-separated.
    pub path: String,
    pub content: String,
}

/// Marker naming the ibc that wrote `.ibc/` (see `marker`).
pub const MARKER: &str = ".ibc/VERSION";

/// What `.ibc/VERSION` holds: the identity of this binary's patch plus a hash of the files
/// `game::sdk_files` writes, so two builds of the same version with a different SDK are told apart.
pub fn marker() -> String {
    let mut h = Sha256::new();
    for KitFile { path, content } in game::sdk_files() {
        h.update((path.len() as u64).to_le_bytes());
        h.update(path.as_bytes());
        h.update((content.len() as u64).to_le_bytes());
        h.update(content.as_bytes());
    }
    let kit: String = h
        .finalize()
        .iter()
        .take(8)
        .map(|b| format!("{b:02x}"))
        .collect();
    format!(
        "ibc {}\nengine {}\nabi {}\nruleset {}\nkit {kit}\n",
        env!("CARGO_PKG_VERSION"),
        TheGame::ENGINE_VERSION,
        TheGame::ABI_VERSION,
        crate::ruleset_hash(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_sorted_and_unique() {
        assert!(
            FILES.windows(2).all(|w| w[0].0 < w[1].0),
            "build.rs must emit sorted, unique paths"
        );
    }
}
