//! Upload-time validation of a bot module, without wasmtime: the same rules as `ibc_runner::check_wasm`
//! (imports only from the game's import module and the supported WASI subset, exports `_start: () -> ()`
//! and `memory`) plus a size cap and a cap on the declared initial memory. A module that passes here can
//! still be rejected by the runner's compiler (the worker then fails the job with `retryable: false`); this
//! check exists to turn the common mistakes into an immediate, readable upload error.
//!
//! What a bot may import depends on the patch (`Abi`): the coordinator re-runs this check on every live
//! submission when the current patch changes (`crate::patch`). `detect_languages` reads what a module says
//! about the language it was built from.

use ibc_game::GameInfo;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use wasmparser::{ExternalKind, Parser, Payload, TypeRef, Validator, WasmFeatures};

pub const WASI_MODULE: &str = "wasi_snapshot_preview1";
/// `ibc_runner::WASI_IMPORTS` (`platform/runner/src/wasi.rs`).
pub const WASI_IMPORTS: &[&str] = &[
    "fd_write",
    "proc_exit",
    "environ_sizes_get",
    "environ_get",
    "args_sizes_get",
    "args_get",
    "clock_time_get",
    "random_get",
    "fd_close",
    "fd_seek",
    "fd_fdstat_get",
    "fd_prestat_get",
    "fd_prestat_dir_name",
    "fd_read",
    "path_open",
    "sched_yield",
    "poll_oneoff",
];

const PAGE: u64 = 65_536;

/// WebAssembly 2.0, what a `wasm32-wasip1` toolchain emits, plus exception handling in its standard
/// (exnref) encoding, which C++ bots built with exceptions use. The legacy encoding (`try`/`catch`) is
/// refused, as the runner's Wasmtime config refuses it. No threads, GC, memory64 or components.
pub const FEATURES: WasmFeatures = WasmFeatures::WASM2.union(WasmFeatures::EXCEPTIONS);

/// The imports a patch offers a bot. The defaults are this build's lists (`Abi::of`); a patch registered
/// with an `imports` object overrides either list (`Imports`, docs/release.md, "Revalidation").
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Abi {
    /// Functions of the game's import module (`GameInfo::import_module`).
    pub ibc: Vec<String>,
    /// Functions of module `wasi_snapshot_preview1`.
    pub wasi: Vec<String>,
}

impl Abi {
    /// This build's: every import of `game`, and the WASI functions the runner provides.
    pub fn of(game: &GameInfo) -> Abi {
        let strings = |names: &[&str]| names.iter().map(|s| s.to_string()).collect();
        Abi {
            ibc: strings(&game.imports),
            wasi: strings(WASI_IMPORTS),
        }
    }
}

/// An `Abi` as the `imports` object of `POST /v1/admin/patch` gives it, and as a patch stores it: a list it
/// leaves out is this build's.
#[derive(Debug, Deserialize)]
pub struct Imports {
    pub ibc: Option<Vec<String>>,
    pub wasi: Option<Vec<String>>,
}

impl Imports {
    /// The lists given, and `build`'s (`Abi::of`) for those left out.
    pub fn over(self, build: Abi) -> Abi {
        Abi {
            ibc: self.ibc.unwrap_or(build.ibc),
            wasi: self.wasi.unwrap_or(build.wasi),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub max_bytes: usize,
    /// Cap on the initial linear memory: the game's `memory_bytes` times the language's row (the runner also
    /// caps growth with it).
    pub max_memory_bytes: u64,
}

/// The parser's message on one line.
fn invalid(e: wasmparser::BinaryReaderError) -> String {
    format!(
        "invalid wasm: {}",
        e.message().split_whitespace().collect::<Vec<_>>().join(" ")
    )
}

/// `check_against` this build's ABI of `game`.
pub fn check_wasm(wasm: &[u8], limits: &Limits, game: &GameInfo) -> Result<(), String> {
    check_against(wasm, limits, game.import_module, &Abi::of(game))
}

/// `Ok(())` or a message fit to show to the team that uploaded the module. `module` is the game's import
/// module, whose functions `abi.ibc` lists.
pub fn check_against(wasm: &[u8], limits: &Limits, module: &str, abi: &Abi) -> Result<(), String> {
    if wasm.is_empty() {
        return Err("empty upload".into());
    }
    if wasm.len() > limits.max_bytes {
        return Err(format!(
            "module is {} bytes, the limit is {}",
            wasm.len(),
            limits.max_bytes
        ));
    }
    Validator::new_with_features(FEATURES)
        .validate_all(wasm)
        .map_err(invalid)?;

    let bad = invalid;
    let mut types: Vec<(usize, usize)> = Vec::new(); // (params, results) per type index
    let mut funcs: Vec<u32> = Vec::new(); // type index per function index (imports first)
    let mut memories: Vec<wasmparser::MemoryType> = Vec::new();
    let mut exports: HashMap<String, (ExternalKind, u32)> = HashMap::new();
    let mut unsupported: Vec<String> = Vec::new();

    for payload in Parser::new(0).parse_all(wasm) {
        match payload.map_err(bad)? {
            Payload::TypeSection(reader) => {
                for ty in reader.into_iter_err_on_gc_types() {
                    let ty = ty.map_err(bad)?;
                    types.push((ty.params().len(), ty.results().len()));
                }
            }
            Payload::ImportSection(reader) => {
                for import in reader.into_imports() {
                    let import = import.map_err(bad)?;
                    let known = match import.module {
                        m if m == module => abi.ibc.iter().any(|n| n == import.name),
                        WASI_MODULE => abi.wasi.iter().any(|n| n == import.name),
                        _ => false,
                    };
                    match import.ty {
                        TypeRef::Func(ty) if known => funcs.push(ty),
                        TypeRef::Func(ty) => {
                            funcs.push(ty);
                            unsupported.push(format!("{}.{}", import.module, import.name));
                        }
                        _ => unsupported.push(format!("{}.{}", import.module, import.name)),
                    }
                }
            }
            Payload::FunctionSection(reader) => {
                for ty in reader {
                    funcs.push(ty.map_err(bad)?);
                }
            }
            Payload::MemorySection(reader) => {
                for m in reader {
                    memories.push(m.map_err(bad)?);
                }
            }
            Payload::ExportSection(reader) => {
                for e in reader {
                    let e = e.map_err(bad)?;
                    exports.insert(e.name.to_string(), (e.kind, e.index));
                }
            }
            _ => {}
        }
    }

    if !unsupported.is_empty() {
        return Err(format!("unsupported imports: {}", unsupported.join(", ")));
    }
    let start_ok = match exports.get("_start") {
        Some(&(ExternalKind::Func, index)) => funcs
            .get(index as usize)
            .and_then(|&ty| types.get(ty as usize))
            .is_some_and(|&(params, results)| params == 0 && results == 0),
        _ => false,
    };
    if !start_ok {
        return Err(
            "missing export `_start` of type () -> () (build a wasm32-wasip1 command module)"
                .into(),
        );
    }
    // Imported memories were rejected above, so the memory index space is the memory section.
    let memory = match exports.get("memory") {
        Some(&(ExternalKind::Memory, index)) => memories.get(index as usize),
        _ => None,
    };
    let Some(memory) = memory else {
        return Err("missing export `memory`".into());
    };
    let initial = memory.initial.saturating_mul(PAGE);
    if initial > limits.max_memory_bytes {
        return Err(format!(
            "initial memory is {initial} bytes, the limit is {} (the runner caps a bot at that size)",
            limits.max_memory_bytes
        ));
    }
    Ok(())
}

pub use ibc_replay::{detect_languages, LANGUAGE_SECTION};

#[cfg(test)]
mod tests {
    use super::*;
    use ibc_game::Rules;
    use ibc_testgame::{TestGame, TestRules};

    /// The modules platform/runner/tests/exceptions.rs gives the runner, which imports from the test game:
    /// both sides must agree on them.
    const THROWER: &str = include_str!("../../runner/tests/fixtures/thrower.wat");
    const LEGACY: &str = include_str!("../../runner/tests/fixtures/legacy.wat");

    const LIMITS: Limits = Limits {
        max_bytes: 1 << 20,
        max_memory_bytes: 1 << 20,
    };

    /// A game whose bots import `end_turn` and `act` from `module`.
    fn game(module: &'static str) -> GameInfo {
        GameInfo {
            limits: ibc_game::limits::Limits {
                languages: Vec::new(),
                memory_bytes: 1 << 20,
                stack_limit: 1 << 16,
            },
            import_module: module,
            imports: vec!["end_turn", "act"],
            abi_version: 1,
            engine_version: "0.0.0",
        }
    }

    #[test]
    fn exceptions_are_accepted_in_the_standard_encoding_only() {
        let game = GameInfo::of::<TestGame>(&TestRules::builtin());
        assert_eq!(
            check_wasm(&wat::parse_str(THROWER).unwrap(), &LIMITS, &game),
            Ok(())
        );
        let err = check_wasm(&wat::parse_str(LEGACY).unwrap(), &LIMITS, &game).unwrap_err();
        assert!(
            err.starts_with("invalid wasm") && err.contains("legacy_exceptions feature required"),
            "{err}"
        );
    }

    #[test]
    fn game_imports_come_from_the_games_module() {
        let bot = |module: &str| {
            wat::parse_str(format!(
                r#"(module (import "{module}" "end_turn" (func)) (memory (export "memory") 1)
                     (func (export "_start")))"#
            ))
            .unwrap()
        };
        let game = game("arena");
        assert_eq!(check_wasm(&bot("arena"), &LIMITS, &game), Ok(()));
        assert_eq!(
            check_wasm(&bot("ibc"), &LIMITS, &game),
            Err("unsupported imports: ibc.end_turn".into())
        );
        let patch = Imports {
            ibc: None,
            wasi: Some(Vec::new()),
        }
        .over(Abi::of(&game));
        assert_eq!(
            (patch.ibc, patch.wasi),
            (vec!["end_turn".into(), "act".into()], vec![])
        );
    }
}
