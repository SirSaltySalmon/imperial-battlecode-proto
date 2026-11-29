//! The SDKs this kit ships, checked against the game: the C++ ABI header mirrors the Rust ABI crate (its
//! constants, records and imports), and where wasi-sdk is present the C++ SDK and starter bot compile.

use crate::build::cpp::{build, is_cpp_bot, TARGET};
use crate::game::TheGame;
use crate::toolchain;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

const RUST_ABI: &str = include_str!("../../../abi/src/lib.rs");
const CPP_ABI: &str = include_str!("../../../../sdk/cpp/ibc_abi.h");

/// (type, value) with the value normalised: integers and `a << b` are evaluated, anything else is kept as text.
fn value(rhs: &str) -> String {
    let int = |s: &str| s.trim().replace('_', "").parse::<i128>().ok();
    let rhs = rhs.trim();
    match rhs.split_once("<<") {
        Some((a, b)) => match (int(a), int(b)) {
            (Some(a), Some(b)) => (a << b).to_string(),
            _ => rhs.to_string(),
        },
        None => int(rhs).map_or(rhs.to_string(), |v| v.to_string()),
    }
}

/// `pub const NAME: T = V;` lines of the Rust crate, as name -> (C++ type, value).
fn rust_consts() -> BTreeMap<String, (String, String)> {
    let mut out = BTreeMap::new();
    for line in RUST_ABI.lines() {
        let Some(rest) = line.strip_prefix("pub const ") else {
            continue;
        };
        let (name, rest) = rest.split_once(':').expect("const without a type");
        let (ty, rhs) = rest.split_once('=').expect("const without a value");
        let ty = match ty.trim() {
            "i32" => "int32_t",
            "u32" => "uint32_t",
            "u8" => "uint8_t",
            "u64" => "uint64_t",
            "&str" => "char[]",
            other => panic!("const {name}: teach this test (and ibc_abi.h) about type {other}"),
        };
        out.insert(
            name.to_string(),
            (ty.to_string(), value(rhs.trim_end_matches(';'))),
        );
    }
    out
}

/// `inline constexpr T NAME = V;` lines of the header.
fn cpp_consts() -> BTreeMap<String, (String, String)> {
    let mut out = BTreeMap::new();
    for line in CPP_ABI.lines() {
        let Some(rest) = line.strip_prefix("inline constexpr ") else {
            continue;
        };
        let (decl, rhs) = rest.split_once('=').expect("constexpr without a value");
        let (ty, name) = decl
            .trim()
            .split_once(' ')
            .expect("constexpr without a name");
        let (ty, name) = match name.strip_suffix("[]") {
            Some(n) => (format!("{ty}[]"), n),
            None => (ty.to_string(), name),
        };
        let old = out.insert(name.to_string(), (ty, value(rhs.trim_end_matches(';'))));
        assert!(old.is_none(), "{name} is defined twice in ibc_abi.h");
    }
    out
}

/// Records as name -> flattened field list (`charges[2]` for arrays).
fn rust_records() -> BTreeMap<String, Vec<String>> {
    let mut out = BTreeMap::new();
    let mut current: Option<(String, Vec<String>)> = None;
    for line in RUST_ABI.lines() {
        if let Some(rest) = line.strip_prefix("pub struct ") {
            current = Some((rest.trim_end_matches('{').trim().to_string(), Vec::new()));
        } else if line.starts_with('}') {
            if let Some((name, fields)) = current.take() {
                out.insert(name, fields);
            }
        } else if let (Some((name, fields)), Some(rest)) =
            (current.as_mut(), line.trim().strip_prefix("pub "))
        {
            let (field, ty) = rest
                .trim_end_matches(',')
                .split_once(':')
                .expect("field without a type");
            match ty.trim() {
                "i32" => fields.push(field.to_string()),
                arr => {
                    let n = arr.strip_prefix("[i32; ").and_then(|a| a.strip_suffix(']'));
                    let n = n.unwrap_or_else(|| {
                        panic!("{name}.{field}: records are made of i32 only, found {arr}")
                    });
                    fields.push(format!("{field}[{n}]"));
                }
            }
        }
    }
    out
}

/// Header records as name -> (fields, the size its `static_assert` claims).
fn cpp_records() -> BTreeMap<String, (Vec<String>, usize)> {
    let mut out: BTreeMap<String, (Vec<String>, usize)> = BTreeMap::new();
    let mut current: Option<(String, Vec<String>)> = None;
    for line in CPP_ABI.lines() {
        if let Some(rest) = line.strip_prefix("struct ") {
            current = Some((rest.trim_end_matches('{').trim().to_string(), Vec::new()));
        } else if line.starts_with("};") {
            if let Some((name, fields)) = current.take() {
                out.insert(name, (fields, 0));
            }
        } else if let Some(rest) = line.strip_prefix("static_assert(sizeof(") {
            let (name, size) = rest
                .split_once(") == ")
                .expect("static_assert(sizeof(T) == N);");
            out.get_mut(name)
                .expect("static_assert before its struct")
                .1 = size.trim_end_matches(");").parse().unwrap();
        } else if let Some((_, fields)) = current.as_mut() {
            let line = line.trim();
            if line.is_empty() || line.starts_with("//") {
                continue;
            }
            let field = line
                .strip_prefix("int32_t ")
                .and_then(|f| f.strip_suffix(';'));
            fields.push(
                field
                    .unwrap_or_else(|| {
                        panic!("record fields must be `int32_t name;`, found `{line}`")
                    })
                    .to_string(),
            );
        }
    }
    out
}

fn i32s(fields: &[String]) -> usize {
    fields
        .iter()
        .map(|f| {
            f.split_once('[')
                .map_or(1, |(_, n)| n.trim_end_matches(']').parse().unwrap())
        })
        .sum()
}

#[test]
fn abi_header_constants_match_the_rust_crate() {
    let (rust, cpp) = (rust_consts(), cpp_consts());
    assert!(rust.len() > 100, "the parser lost the Rust constants");
    for (name, want) in &rust {
        assert_eq!(
            cpp.get(name),
            Some(want),
            "sdk/cpp/ibc_abi.h: {name} is missing or differs from crates/abi"
        );
    }
    for name in cpp.keys() {
        assert!(
            rust.contains_key(name),
            "sdk/cpp/ibc_abi.h: {name} does not exist in crates/abi"
        );
    }
    assert_eq!(cpp["TILE"].1, ibc_abi::TILE.to_string());
    assert_eq!(cpp["S_REVEALED"].1, ibc_abi::S_REVEALED.to_string());
}

#[test]
fn abi_header_records_match_the_rust_crate() {
    use ibc_abi::*;
    use std::mem::size_of;
    macro_rules! sizes { ($($t:ident),*) => { BTreeMap::from([$((stringify!($t), size_of::<$t>())),*]) } }
    let real = sizes!(
        UnitInfo,
        SoundInfo,
        ProjectileInfo,
        EffectInfo,
        MatchInfo,
        MapInfo,
        SiteInfo,
        DropInfo,
        EventInfo,
        CoreRules,
        WeaponRules,
        AbilityRules,
        ItemRules,
        KitRules,
        RosterInfo,
        RoundInfo
    );
    let (rust, cpp) = (rust_records(), cpp_records());
    assert_eq!(
        rust.keys().map(String::as_str).collect::<Vec<_>>(),
        real.keys().copied().collect::<Vec<_>>()
    );
    assert_eq!(
        cpp.keys().collect::<Vec<_>>(),
        rust.keys().collect::<Vec<_>>(),
        "record set differs"
    );
    for (name, fields) in &rust {
        let (cpp_fields, asserted) = &cpp[name];
        assert_eq!(
            cpp_fields, fields,
            "sdk/cpp/ibc_abi.h: fields of {name} differ from crates/abi"
        );
        assert_eq!(
            real[name.as_str()],
            4 * i32s(fields),
            "{name}: the Rust parser miscounted"
        );
        assert_eq!(
            *asserted,
            real[name.as_str()],
            "sdk/cpp/ibc_abi.h: static_assert(sizeof({name})) is wrong"
        );
    }
}

#[test]
fn abi_header_declares_every_host_import() {
    let imports = ibc_runner::import_names::<TheGame>();
    for name in &imports {
        let decl = format!("IBC_IMPORT({name})");
        assert_eq!(
            CPP_ABI.matches(&decl).count(),
            1,
            "sdk/cpp/ibc_abi.h must declare {decl} exactly once"
        );
    }
    assert_eq!(
        CPP_ABI.matches("IBC_IMPORT(").count() - 1,
        imports.len(),
        "unknown import declared"
    );
    assert!(CPP_ABI.contains(&format!("import_module(\"{}\")", ibc_abi::IMPORT_MODULE)));
}

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Needs wasi-sdk: skipped (with a note) where `ibc toolchain status` would fail.
#[test]
fn starter_builds_and_geometry_matches_rust_when_toolchain_present() {
    let Ok(sdk) = toolchain::locate() else {
        eprintln!("skipped: no wasi-sdk (set IBC_WASI_SDK or run `ibc toolchain install`)");
        return;
    };
    // The golden values in geom_test.cpp are static_asserts: compiling it is the test.
    let status = Command::new(sdk.clangxx())
        .current_dir(repo().join("sdk/cpp"))
        .args([
            &format!("--target={TARGET}"),
            "-std=c++20",
            "-fsyntax-only",
            "-Wall",
            "-Werror",
            "-I.",
            "tests/geom_test.cpp",
        ])
        .arg(format!("--sysroot={}", sdk.sysroot().display()))
        .status()
        .unwrap();
    assert!(
        status.success(),
        "sdk/cpp/tests/geom_test.cpp failed to compile"
    );

    let starter = repo().join("bots/cpp-starter");
    assert!(is_cpp_bot(&starter));
    let wasm = std::fs::read(build(&starter, true).unwrap()).unwrap();
    ibc_runner::check_wasm::<TheGame>(&wasm).unwrap();
    assert!(
        wasm.len() < 64 << 10,
        "cpp-starter grew to {} bytes: did something pull in iostream or printf?",
        wasm.len()
    );
}
