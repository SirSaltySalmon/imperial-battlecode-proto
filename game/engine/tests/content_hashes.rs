//! Pins the hashes of the shipped ruleset and two maps. They are taken from parsed content, so a parser or
//! dependency change that alters what `rules/*.toml` or a map parses to fails here. A deliberate rules or map
//! change moves them too: update the value and say so in the PR.

use ibc_engine::{Map, Ruleset};

fn map_hash(name: &str) -> u64 {
    let path = format!("{}/../../maps/{name}.ibcmap", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    Map::parse(&text).unwrap().hash()
}

#[test]
fn builtin_ruleset_hash_is_pinned() {
    assert_eq!(
        format!("{:016x}", Ruleset::builtin().hash()),
        "03b745e5b1c47d09"
    );
}

#[test]
fn map_hashes_are_pinned() {
    assert_eq!(
        format!("{:016x}", map_hash("crossfire")),
        "62f9a30768e59533"
    );
    assert_eq!(format!("{:016x}", map_hash("bazaar")), "0ef7c228abc9b9c2");
}
