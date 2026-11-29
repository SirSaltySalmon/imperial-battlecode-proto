//! What a bot may use: its memory, its call depth, and per-language allowances (the `[[language]]` rows of
//! a game's rules), each of which scales a bot's fuel budget and its memory cap by its language. Games never
//! meter bots themselves; the runner and the coordinator's upload check read these numbers from the rules
//! (`Rules::limits`), so local runs and the ladder apply the same ones.

use crate::Fnv;

/// The row a language without its own row gets, and the name of the row that overrides it.
pub const DEFAULT_LANGUAGE: &str = "default";
/// Bytes of one wasm page: memory caps are whole pages.
pub const WASM_PAGE: u64 = 1 << 16;
/// Largest multiplier, in thousandths (x1000), and the smallest (x0.001). The runner's fuel range.
pub const MAX_MILLI: i32 = 1_000_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LanguageRules {
    /// The name a module gives in its `ibc.language` section, or `default`.
    pub name: String,
    /// Multiplier on the per-tick fuel budget, in thousandths (1000 = x1).
    pub fuel_milli: i32,
    /// Multiplier on `memory_bytes`, in thousandths (1000 = x1).
    pub memory_milli: i32,
}

impl LanguageRules {
    /// The `default` row of rules that do not set one: x1 for both.
    pub fn unit() -> LanguageRules {
        LanguageRules {
            name: DEFAULT_LANGUAGE.into(),
            fuel_milli: 1000,
            memory_milli: 1000,
        }
    }

    /// The memory cap of a bot of this language: `memory_bytes` scaled, rounded down to whole wasm pages,
    /// at most the 4 GiB a 32-bit memory can address.
    pub fn memory_cap(&self, memory_bytes: i32) -> u64 {
        let scaled = memory_bytes.max(0) as u64 * self.memory_milli.max(0) as u64 / 1000;
        (scaled / WASM_PAGE * WASM_PAGE).min(WASM_PAGE << 16)
    }
}

/// What a game's rules allow each bot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Per-language allowances, sorted by name (`parse`). Empty: every language gets x1.
    pub languages: Vec<LanguageRules>,
    /// Most linear memory one unit's wasm instance may have, in bytes, before its language's multiplier
    /// (`LanguageRules::memory_cap`).
    pub memory_bytes: i32,
    /// Deepest call stack a bot may build, in stack units (the runner's `stack` module counts them).
    pub stack_limit: u32,
}

impl Limits {
    /// The allowances of a bot written in `language`: its row, else the `default` row, else x1.
    pub fn language(&self, language: &str) -> LanguageRules {
        lookup(&self.languages, language)
    }
}

/// One `[[language]]` row as a rules file gives it. A multiplier it leaves out is `None`, which is x1.
#[derive(Clone, Copy, Debug)]
pub struct RawRow<'a> {
    pub name: &'a str,
    pub fuel_milli: Option<i64>,
    pub memory_milli: Option<i64>,
}

fn name_ok(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 32
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// The `[[language]]` rows, checked and sorted by name so their order in the file does not matter. `rows`
/// gives each row as written, or why it is not a row; the first error is the answer.
pub fn parse<'a>(
    rows: impl IntoIterator<Item = Result<RawRow<'a>, String>>,
) -> Result<Vec<LanguageRules>, String> {
    let rows = rows.into_iter();
    let mut out: Vec<LanguageRules> = Vec::with_capacity(rows.size_hint().0);
    for row in rows {
        let RawRow {
            name,
            fuel_milli,
            memory_milli,
        } = row?;
        if !name_ok(name) {
            return Err(format!(
                "[[language]] name {name:?} must be 1 to 32 of a-z, 0-9 and _"
            ));
        }
        let milli = |key: &str, v: Option<i64>| -> Result<i32, String> {
            let v = v.unwrap_or(1000);
            if !(1..=MAX_MILLI as i64).contains(&v) {
                return Err(format!(
                    "[[language]] {name}: {key} {v} is out of range (1 ..= {MAX_MILLI})"
                ));
            }
            Ok(v as i32)
        };
        let (fuel_milli, memory_milli) = (
            milli("fuel_milli", fuel_milli)?,
            milli("memory_milli", memory_milli)?,
        );
        out.push(LanguageRules {
            name: name.into(),
            fuel_milli,
            memory_milli,
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    if let Some(w) = out.windows(2).find(|w| w[0].name == w[1].name) {
        return Err(format!("[[language]] {} appears twice", w[0].name));
    }
    Ok(out)
}

/// The row of `language` among `rows`: its own, else the `default` row, else x1.
pub fn lookup(rows: &[LanguageRules], language: &str) -> LanguageRules {
    let find = |n: &str| rows.iter().find(|r| r.name == n).cloned();
    find(language)
        .or_else(|| find(DEFAULT_LANGUAGE))
        .unwrap_or_else(LanguageRules::unit)
}

/// Adds the rows to a rules hash.
pub fn hash(rows: &[LanguageRules], h: &mut Fnv) {
    h.u64(rows.len() as u64);
    for r in rows {
        h.bytes(r.name.as_bytes());
        h.i32(r.fuel_milli);
        h.i32(r.memory_milli);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(
        name: &str,
        fuel_milli: Option<i64>,
        memory_milli: Option<i64>,
    ) -> Result<RawRow<'_>, String> {
        Ok(RawRow {
            name,
            fuel_milli,
            memory_milli,
        })
    }

    #[test]
    fn rows_are_sorted_and_looked_up_with_a_default() {
        let r = parse([
            row("python", Some(20000), Some(4000)),
            row("default", Some(500), None),
        ])
        .unwrap();
        assert_eq!(r[0].name, "default");
        assert_eq!(lookup(&r, "python").fuel_milli, 20000);
        assert_eq!(
            lookup(&r, "zig"),
            LanguageRules {
                name: "default".into(),
                fuel_milli: 500,
                memory_milli: 1000
            }
        );
        assert_eq!(lookup(&[], "rust"), LanguageRules::unit());
    }

    #[test]
    fn bad_rows_are_refused() {
        assert!(parse([row("Rust", None, None)]).is_err());
        assert!(parse([row("rust", Some(0), None)]).is_err());
        assert!(parse([row("rust", None, None), row("rust", None, None)]).is_err());
        let not_a_row = parse([row("rust", None, None), Err("not a row".into())]);
        assert_eq!(not_a_row, Err("not a row".into()));
    }

    #[test]
    fn the_memory_cap_is_whole_pages() {
        let mut l = LanguageRules::unit();
        assert_eq!(l.memory_cap(8 << 20), 8 << 20);
        l.memory_milli = 1500;
        assert_eq!(l.memory_cap(8 << 20), 12 << 20);
        l.memory_milli = 1001;
        assert_eq!(l.memory_cap(8 << 20), 8 << 20); // 8 MiB + 8 KiB rounds down to 128 pages
        l.memory_milli = MAX_MILLI;
        assert_eq!(l.memory_cap(i32::MAX), 1 << 32);
    }

    #[test]
    fn every_table_hashes_apart() {
        let of = |rows: &[LanguageRules]| {
            let mut h = Fnv::new();
            hash(rows, &mut h);
            h.finish()
        };
        let mut x2 = LanguageRules::unit();
        x2.fuel_milli = 2000;
        let tables = [vec![], vec![LanguageRules::unit()], vec![x2]];
        for (i, a) in tables.iter().enumerate() {
            for b in &tables[i + 1..] {
                assert_ne!(of(a), of(b), "{a:?} and {b:?}");
            }
        }
    }
}
