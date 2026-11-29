//! C++ bots: `src/**/*.cpp` compiled and linked by wasi-sdk's clang for `wasm32-wasip1`, in one direct
//! clang invocation (no CMake, no Ninja). The game's SDK headers are embedded in this binary
//! (`game::cpp_headers`) and written to `<bot_dir>/.ibc/include`, so a bot directory builds anywhere `ibc`
//! and wasi-sdk exist.
//!
//! A bot may carry an `ibc.toml`:
//!
//! ```toml
//! [cpp]
//! exceptions = true   # default false: -fno-exceptions gives smaller, cheaper wasm
//! ```

use crate::{game, toolchain};
use anyhow::{bail, Context, Result};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const TARGET: &str = "wasm32-wasip1";
pub const CONFIG_FILE: &str = "ibc.toml";

/// Stack of a bot instance, the same as a Rust bot gets from rustc.
const STACK_BYTES: u32 = 1 << 20;

#[derive(Deserialize, Default, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
struct BotConfig {
    #[serde(default)]
    cpp: CppConfig,
}

#[derive(Deserialize, Default, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
struct CppConfig {
    /// Build with C++ exceptions (the wasm exception-handling proposal) instead of `-fno-exceptions`.
    #[serde(default)]
    exceptions: bool,
}

fn load_config(dir: &Path) -> Result<BotConfig> {
    let path = dir.join(CONFIG_FILE);
    if !path.is_file() {
        return Ok(BotConfig::default());
    }
    let text =
        std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))
}

/// Does `dir` hold C++ sources directly in `src/`? (Language detection; the build also takes subdirectories.)
pub fn is_cpp_bot(dir: &Path) -> bool {
    std::fs::read_dir(dir.join("src"))
        .map(|entries| {
            entries
                .flatten()
                .any(|e| is_cpp(&e.path()) && e.path().is_file())
        })
        .unwrap_or(false)
}

fn is_cpp(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "cpp")
}

/// Every `.cpp` under `dir/src`, as sorted `/`-separated paths relative to `dir` (so the command line,
/// and with it the output, does not depend on directory order or on where the bot lives).
fn sources(dir: &Path) -> Result<Vec<String>> {
    fn walk(at: &Path, rel: &str, out: &mut Vec<String>) -> Result<()> {
        for entry in std::fs::read_dir(at).with_context(|| format!("reading {}", at.display()))? {
            let entry = entry.with_context(|| format!("reading {}", at.display()))?;
            let (path, name) = (
                entry.path(),
                entry.file_name().to_string_lossy().into_owned(),
            );
            let rel = format!("{rel}/{name}");
            if path.is_dir() {
                walk(&path, &rel, out)?;
            } else if is_cpp(&path) {
                out.push(rel);
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(&dir.join("src"), "src", &mut out)?;
    out.sort();
    Ok(out)
}

/// Write `content` unless the file already holds it (keeps mtimes quiet for editors and build caches).
fn write_if_changed(path: &Path, content: &[u8]) -> Result<()> {
    if std::fs::read(path).ok().as_deref() != Some(content) {
        std::fs::write(path, content).with_context(|| format!("writing {}", path.display()))?;
    }
    Ok(())
}

/// The clang arguments after the program name. Paths are relative to the bot directory.
fn clang_args(
    sysroot: &Path,
    sources: &[String],
    has_include_dir: bool,
    exceptions: bool,
    release: bool,
) -> Vec<String> {
    let mut args: Vec<String> = vec![
        format!("--target={TARGET}"),
        format!("--sysroot={}", sysroot.display()),
        "-std=c++20".into(),
        "-msimd128".into(),
        "-mbulk-memory".into(),
        "-Wall".into(),
        "-I.ibc/include".into(),
        "-Isrc".into(),
    ];
    if has_include_dir {
        args.push("-Iinclude".into());
    }
    if release {
        args.extend(["-O2".into(), "-DNDEBUG".into(), "-Wl,--strip-all".into()]);
    } else {
        args.extend(["-O0".into(), "-g".into()]);
    }
    if exceptions {
        // The standard (exnref) encoding, not the legacy one; clang then links the `eh` libc++ of the sysroot.
        args.extend([
            "-fwasm-exceptions".into(),
            "-mllvm".into(),
            "-wasm-use-legacy-eh=false".into(),
        ]);
    } else {
        args.push("-fno-exceptions".into());
    }
    args.extend(sources.iter().cloned());
    if exceptions {
        args.push("-lunwind".into());
    }
    args.push(format!("-Wl,-z,stack-size={STACK_BYTES}"));
    // Never let a wasm-opt that happens to be on PATH rewrite the module: fuel use must not depend on it.
    args.push("--no-wasm-opt".into());
    args.extend(["-o".into(), ".ibc/build/bot.wasm".into()]);
    args
}

/// Build the bot in `dir` and return the path of the linked wasm.
pub fn build(dir: &Path, release: bool) -> Result<PathBuf> {
    let config = load_config(dir)?;
    let sources = sources(dir)?;
    if sources.is_empty() {
        bail!("{}: no .cpp files under src/", dir.display());
    }
    let sdk = toolchain::locate().context("C++ bots are built with wasi-sdk")?;

    let include = dir.join(".ibc").join("include");
    let out_dir = dir.join(".ibc").join("build");
    for d in [&include, &out_dir] {
        std::fs::create_dir_all(d).with_context(|| format!("creating {}", d.display()))?;
    }
    for (name, content) in game::cpp_headers() {
        write_if_changed(&include.join(name), content.as_bytes())?;
    }

    let mut cmd = Command::new(sdk.clangxx());
    cmd.current_dir(dir).args(clang_args(
        &sdk.sysroot(),
        &sources,
        dir.join("include").is_dir(),
        config.cpp.exceptions,
        release,
    ));
    // The build is a function of the sources and the SDK: do not let the caller's environment add flags or paths.
    for var in [
        "CPATH",
        "C_INCLUDE_PATH",
        "CPLUS_INCLUDE_PATH",
        "LIBRARY_PATH",
        "CCC_OVERRIDE_OPTIONS",
        "CLANG_CONFIG_FILE_SYSTEM_DIR",
    ] {
        cmd.env_remove(var);
    }
    let status = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .with_context(|| format!("running {}", sdk.clangxx().display()))?;
    if !status.success() {
        bail!("clang++ failed in {} ({status})", dir.display());
    }
    Ok(out_dir.join("bot.wasm"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_defaults_and_rejects_unknown_keys() {
        assert_eq!(
            toml::from_str::<BotConfig>("").unwrap(),
            BotConfig::default()
        );
        assert!(
            toml::from_str::<BotConfig>("[cpp]\nexceptions = true\n")
                .unwrap()
                .cpp
                .exceptions
        );
        assert!(toml::from_str::<BotConfig>("[cpp]\nflags = [\"-O3\"]\n").is_err());
    }

    #[test]
    fn exceptions_are_opt_in() {
        let src = vec!["src/main.cpp".to_string()];
        let plain = clang_args(Path::new("/sdk/sysroot"), &src, false, false, true);
        assert!(
            plain.iter().any(|a| a == "-fno-exceptions") && !plain.iter().any(|a| a == "-lunwind")
        );
        assert!([
            "-O2",
            "-std=c++20",
            "-msimd128",
            "-mbulk-memory",
            "--no-wasm-opt"
        ]
        .iter()
        .all(|f| plain.iter().any(|a| a == f)));
        let eh = clang_args(Path::new("/sdk/sysroot"), &src, false, true, true);
        assert!(!eh.iter().any(|a| a == "-fno-exceptions"));
        assert!(
            ["-fwasm-exceptions", "-wasm-use-legacy-eh=false", "-lunwind"]
                .iter()
                .all(|f| eh.iter().any(|a| a == f))
        );
    }
}
