//! The test game's rules: two named sources of `key = value` lines (`#` starts a comment) in which every
//! key appears exactly once. `match` sets the game, `limits` what each bot may use, with one
//! `language = <name> [<fuel_milli> [<memory_milli>]]` line per row of the language table.

use ibc_game::limits::{self, LanguageRules, Limits, RawRow};
use ibc_game::{Fnv, Rules};
use std::ops::RangeInclusive;

/// The built-in `match` source.
pub const MATCH_RULES: &str = "\
# Units per team, and the ticks a match lasts.
units = 3
ticks = 200
# Fuel per unit and tick, burst_x times as much every burst_every ticks (from tick 0).
fuel = 100000
burst_every = 10
burst_x = 10
# The farthest one push moves, and the bytes of each team's memory.
max_step = 8
memory = 64
";

/// The built-in `limits` source.
pub const LIMITS_RULES: &str = "\
memory_bytes = 12582912
stack_limit = 32768
language = default 1000 1000
";

/// The names of the sources, in the order `Rules::sources` gives them.
const SOURCES: [&str; 2] = ["match", "limits"];

const MATCH_KEYS: [&str; 7] = [
    "units",
    "ticks",
    "fuel",
    "burst_every",
    "burst_x",
    "max_step",
    "memory",
];
const LIMITS_KEYS: [&str; 3] = ["memory_bytes", "stack_limit", "language"];

#[derive(Clone, Debug)]
pub struct TestRules {
    /// Units per team.
    pub units: u32,
    pub ticks: u32,
    pub fuel: u64,
    pub burst_every: u32,
    pub burst_x: u64,
    pub max_step: u32,
    /// Bytes of each team's memory.
    pub memory: u32,
    pub memory_bytes: i32,
    pub stack_limit: u32,
    pub languages: Vec<LanguageRules>,
    /// The texts these rules were parsed from, in the order of `SOURCES`.
    source: [String; 2],
}

impl TestRules {
    /// Rules parsed from a `match` and a `limits` source, or the first problem with them.
    pub fn parse(match_text: &str, limits_text: &str) -> Result<TestRules, String> {
        let m = lines(match_text)?;
        only(&m, &MATCH_KEYS)?;
        let l = lines(limits_text)?;
        only(&l, &LIMITS_KEYS)?;
        let rows = l
            .iter()
            .filter(|(k, _)| *k == "language")
            .map(|(_, v)| row(v));
        Ok(TestRules {
            units: int(&m, "units", 1..=64)? as u32,
            ticks: int(&m, "ticks", 1..=1_000_000)? as u32,
            fuel: int(&m, "fuel", 1..=1 << 40)? as u64,
            burst_every: int(&m, "burst_every", 1..=1_000_000)? as u32,
            burst_x: int(&m, "burst_x", 1..=1000)? as u64,
            max_step: int(&m, "max_step", 0..=1_000_000)? as u32,
            memory: int(&m, "memory", 0..=1 << 16)? as u32,
            memory_bytes: int(&l, "memory_bytes", 0..=i32::MAX as i64)? as i32,
            stack_limit: int(&l, "stack_limit", 1..=u32::MAX as i64)? as u32,
            languages: limits::parse(rows)?,
            source: [match_text.to_string(), limits_text.to_string()],
        })
    }
}

impl Rules for TestRules {
    fn builtin() -> TestRules {
        TestRules::parse(MATCH_RULES, LIMITS_RULES).expect("the built-in rules parse")
    }

    fn hash(&self) -> u64 {
        let mut h = Fnv::new();
        let numbers = [
            self.units as u64,
            self.ticks as u64,
            self.fuel,
            self.burst_every as u64,
            self.burst_x,
            self.max_step as u64,
            self.memory as u64,
            self.memory_bytes as u64,
            self.stack_limit as u64,
        ];
        for v in numbers {
            h.u64(v);
        }
        limits::hash(&self.languages, &mut h);
        h.finish()
    }

    fn limits(&self) -> Limits {
        Limits {
            languages: self.languages.clone(),
            memory_bytes: self.memory_bytes,
            stack_limit: self.stack_limit,
        }
    }

    fn sources(&self) -> Vec<(String, String)> {
        let named = SOURCES.iter().zip(&self.source);
        named.map(|(n, t)| (n.to_string(), t.clone())).collect()
    }

    /// Each of `SOURCES` exactly once, in any order, and nothing else.
    fn from_sources(sources: &[(&str, &str)]) -> Result<TestRules, String> {
        let mut texts: [Option<&str>; 2] = [None; 2];
        for &(name, text) in sources {
            let i = SOURCES
                .iter()
                .position(|n| *n == name)
                .ok_or_else(|| format!("unknown rules source {name:?}"))?;
            if texts[i].replace(text).is_some() {
                return Err(format!("rules source {name:?} is given twice"));
            }
        }
        let text =
            |i: usize| texts[i].ok_or_else(|| format!("rules source {:?} is missing", SOURCES[i]));
        TestRules::parse(text(0)?, text(1)?)
    }
}

/// The `key = value` lines of a text, in order, without comments and blank lines.
pub(crate) fn lines(text: &str) -> Result<Vec<(&str, &str)>, String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or_default().trim();
        if line.is_empty() {
            continue;
        }
        let (k, v) = line
            .split_once('=')
            .ok_or_else(|| format!("{line:?} is not a `key = value` line"))?;
        out.push((k.trim(), v.trim()));
    }
    Ok(out)
}

/// An error naming the first key that is not one of `keys`.
pub(crate) fn only(lines: &[(&str, &str)], keys: &[&str]) -> Result<(), String> {
    match lines.iter().find(|(k, _)| !keys.contains(k)) {
        Some((k, _)) => Err(format!("unknown key {k:?}")),
        None => Ok(()),
    }
}

/// The value of `key`, which must appear exactly once, as an integer in `range`.
pub(crate) fn int(
    lines: &[(&str, &str)],
    key: &str,
    range: RangeInclusive<i64>,
) -> Result<i64, String> {
    let mut values = lines.iter().filter(|(k, _)| *k == key).map(|(_, v)| *v);
    let v = values.next().ok_or_else(|| format!("{key} is missing"))?;
    if values.next().is_some() {
        return Err(format!("{key} is given twice"));
    }
    let n: i64 = v
        .parse()
        .map_err(|_| format!("{key} = {v:?} is not an integer"))?;
    if !range.contains(&n) {
        let (lo, hi) = (range.start(), range.end());
        return Err(format!("{key} = {n} is out of range ({lo} ..= {hi})"));
    }
    Ok(n)
}

/// One `language` row: a name, then the fuel and memory multipliers, each x1 if left out.
fn row(v: &str) -> Result<RawRow<'_>, String> {
    let parts: Vec<&str> = v.split_whitespace().collect();
    if parts.is_empty() || parts.len() > 3 {
        return Err(format!(
            "language = {v:?}: give a name and at most two multipliers"
        ));
    }
    let milli = |i: usize| -> Result<Option<i64>, String> {
        match parts.get(i) {
            None => Ok(None),
            Some(p) => p
                .parse()
                .map(Some)
                .map_err(|_| format!("language = {v:?}: {p:?} is not an integer")),
        }
    };
    Ok(RawRow {
        name: parts[0],
        fuel_milli: milli(1)?,
        memory_milli: milli(2)?,
    })
}
