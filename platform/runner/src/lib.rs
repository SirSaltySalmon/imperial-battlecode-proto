//! Wasmtime host: runs a match between two wasm bots on any `ibc_game::Game` and records the replay.
//!
//! Bots are `wasm32-wasip1` command modules. Every unit gets its own instance of its team's module;
//! `_start` never returns and calls the import `end_turn` once per tick. See `vm` for the fuel model and the
//! host calls, `stack` for the recursion limit and `wasi` for the (deterministic, hand-written) WASI shim.

mod stack;
mod vm;
mod wasi;

use anyhow::{anyhow, bail, Context as _, Result};
use ibc_game::{Game, Rules};
use ibc_replay::{
    hash_hex, sha256_hex, BotInfo, Fault, Header, HeaderRules, MatchResult, Record, Replay, ReplayWriter, Summary,
    TeamFuel, TeamSummary,
};
use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use vm::{lock, TurnEnd, UnitData, UnitVm};
use wasmtime::{Collector, Config, Engine, ExternType, Linker, Module};

pub use ibc_game::import_names;
pub use wasi::SUPPORTED as WASI_IMPORTS;

/// Exact version of the `wasmtime` crate this host is built with (pinned with `=` in Cargo.toml).
pub const WASMTIME_VERSION: &str = "51.0.0";
/// Default cap of a unit's captured log.
pub const DEFAULT_LOG_LIMIT: usize = 256 << 10;
/// Largest `stack_limit` a ruleset may set: the native stack below is sized for it. Twice the default rule,
/// so a balance patch can raise it without a runner change.
pub const MAX_STACK_UNITS: u32 = 1 << 17;
/// Native stack per stack unit. Wasmtime traps on its own when wasm frames use more than
/// `MAX_STACK_UNITS * NATIVE_BYTES_PER_UNIT` bytes, and that must never come before the deterministic
/// limit. Measured on x64 (`tests/stack.rs`): 8 bytes per unit for thin and i64 frames, at most 15.5 for
/// v128 frames, whose spill slots are as wide on aarch64. 64 is four times the worst measured, eight times at
/// the default `stack_limit`. A frame far larger than its stack units (Cranelift keeping many recomputable
/// values alive across a call) could still exhaust it first; such a bot faults with "call stack exhausted".
const NATIVE_BYTES_PER_UNIT: usize = 64;
/// Stack left on a unit's fiber for host calls below its deepest wasm frame (Wasmtime's default margin).
const HOST_STACK_BYTES: usize = 3 << 19;

pub struct BotSpec {
    pub name: String,
    pub wasm: Vec<u8>,
    /// The bot's language, which picks its row of the rules' `[[language]]` table (fuel and memory
    /// multipliers, `ibc_game::limits`); a language without a row gets the `default` row. `language_of` reads
    /// it from a module.
    pub language: String,
    /// Replaces the fuel multiplier of the language's row (a local experiment, a bench job). Resolution 0.001.
    pub fuel_override: Option<f64>,
}

impl BotSpec {
    /// A bot whose language is what its module says (`language_of`), with no override.
    pub fn new(name: impl Into<String>, wasm: Vec<u8>) -> BotSpec {
        let language = language_of(&wasm);
        BotSpec { name: name.into(), wasm, language, fuel_override: None }
    }
}

/// The language a module names, as the coordinator's upload check reads it (`ibc_replay::detect_languages`):
/// the one it names if it names exactly one, else `default`.
pub fn language_of(wasm: &[u8]) -> String {
    let named = ibc_replay::detect_languages(wasm);
    match (named.len(), named.into_iter().next()) {
        (1, Some(only)) => only,
        _ => ibc_game::limits::DEFAULT_LANGUAGE.to_string(),
    }
}

pub struct MatchConfig<G: Game> {
    pub rules: G::Rules,
    /// The text of the scenario the match is played in (`Game::new`; for the shooter, a map).
    pub scenario: String,
    pub seed: u64,
    /// Team A, team B.
    pub bots: [BotSpec; 2],
    /// Byte cap of each unit's log.
    pub log_limit: usize,
    /// Stop after this many ticks even if the game has not ended the match.
    pub max_ticks: Option<u32>,
    /// Collect `Game::frame_json()` before the first tick and after every step.
    pub frames: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UnitStats {
    pub team: i32,
    /// Fuel consumed (wasm instructions + host call charges).
    pub fuel_used: u64,
    /// Sum of the budgets of the turns this unit was scheduled for.
    pub fuel_granted: u64,
    pub turns: u64,
    pub out_of_fuel_turns: u64,
    /// Most fuel used in one turn.
    pub max_turn: u64,
    pub faulted: bool,
}

pub struct MatchOutput {
    pub replay: Replay,
    /// `replay.encode()`: the bytes of `replay.ibcr`, which `summary.replay_sha256` hashes. Write these rather
    /// than encoding again; the deflate is a large share of a match's cost.
    pub replay_bytes: Vec<u8>,
    pub summary: Summary,
    /// Captured stdout/stderr/`ibc.log` output, indexed by unit id. The replay has the same bytes per turn, but
    /// not the `[ibc] log truncated` notice.
    pub logs: Vec<Vec<u8>>,
    pub frames: Option<Vec<String>>,
    /// Indexed by unit id.
    pub units: Vec<UnitStats>,
}

struct HostEnv {
    engine: Engine,
    /// One linker per game, built on its first match and kept for the process (`linker`).
    linkers: Mutex<HashMap<TypeId, &'static (dyn Any + Send + Sync)>>,
    /// Compiled modules by game, wasm sha256 and stack limit, shared by every match in this process. Keyed
    /// by game because each game's imports decide whether a module is usable (`check_module`).
    modules: Mutex<HashMap<(TypeId, String, u32), Module>>,
}

const MODULE_CACHE_ENTRIES: usize = 64;

fn wt<T>(r: wasmtime::Result<T>) -> Result<T> {
    r.map_err(|e| anyhow!("{e:#}"))
}

fn host() -> Result<&'static HostEnv> {
    static HOST: OnceLock<std::result::Result<HostEnv, String>> = OnceLock::new();
    HOST.get_or_init(|| {
        let build = || -> wasmtime::Result<HostEnv> {
            let mut c = Config::new();
            // Determinism: metered execution, canonical NaNs, deterministic relaxed-simd, no threads.
            c.consume_fuel(true);
            c.cranelift_nan_canonicalization(true);
            c.relaxed_simd_deterministic(true);
            // Recursion is limited deterministically (`stack`); the native stack only has to be larger.
            let wasm_stack = MAX_STACK_UNITS as usize * NATIVE_BYTES_PER_UNIT;
            c.max_wasm_stack(wasm_stack);
            c.async_stack_size(wasm_stack + HOST_STACK_BYTES);
            // (wasmtime is built without its `threads` feature, so the threads proposal cannot be enabled.)
            // Exception handling, for C++ bots built with exceptions: the standard (exnref) encoding only,
            // Wasmtime cannot compile the legacy one. The coordinator's upload check accepts the same
            // (`ibc_coordinator::wasmcheck::FEATURES`). `throw` and `try_table` cost 1 fuel like any
            // instruction; unwinding and the catch are free. Exception objects live in a per-store GC heap
            // with the null collector: a throw is a bump allocation, nothing is ever collected, so no
            // collection can suspend the bot mid-turn (the driver would take that for running out of fuel).
            // The heap has the same cap as the unit's linear memory, separately (`memory_bytes`, 8 MiB): at
            // 24 bytes per throw that is about 350,000 throws per unit per match, then a throw traps
            // ("allocation size too large"). The GC proposal itself (structs, arrays) stays off.
            c.wasm_exceptions(true);
            c.wasm_gc(false);
            c.collector(Collector::Null);
            let engine = Engine::new(&c)?;
            Ok(HostEnv { engine, linkers: Mutex::new(HashMap::new()), modules: Mutex::new(HashMap::new()) })
        };
        build().map_err(|e| format!("{e:#}"))
    })
    .as_ref()
    .map_err(|e| anyhow!("wasmtime setup failed: {e}"))
}

/// The linker of game `G`: the platform's imports, the game's host calls (`vm`) and WASI (`wasi`).
fn linker<G: Game>(env: &HostEnv) -> Result<&'static Linker<UnitData<G>>> {
    let mut linkers = env.linkers.lock().unwrap_or_else(|e| e.into_inner());
    let any = match linkers.get(&TypeId::of::<G>()) {
        Some(&any) => any,
        None => {
            let mut linker = Linker::<UnitData<G>>::new(&env.engine);
            vm::add_to_linker(&mut linker)
                .and_then(|()| wasi::add_to_linker(&mut linker))
                .map_err(|e| anyhow!("wasmtime setup failed: {e:#}"))?;
            let any: &'static (dyn Any + Send + Sync) = Box::leak(Box::new(linker));
            linkers.insert(TypeId::of::<G>(), any);
            any
        }
    };
    Ok(any.downcast_ref().expect("linkers are keyed by their game"))
}

/// Check that a module only needs what this host provides for game `G`. The error lists every offending
/// import.
fn check_module<G: Game>(module: &Module) -> std::result::Result<(), String> {
    let imports = import_names::<G>();
    let mut bad = Vec::new();
    for imp in module.imports() {
        let known = match imp.module() {
            m if m == G::IMPORT_MODULE => imports.contains(&imp.name()),
            wasi::MODULE => WASI_IMPORTS.contains(&imp.name()),
            _ => false,
        };
        if !known || !matches!(imp.ty(), ExternType::Func(_)) {
            bad.push(format!("{}.{}", imp.module(), imp.name()));
        }
    }
    if !bad.is_empty() {
        return Err(format!("unsupported imports: {}", bad.join(", ")));
    }
    match module.get_export("_start") {
        Some(ExternType::Func(f)) if f.params().len() == 0 && f.results().len() == 0 => {}
        _ => return Err("missing export `_start` of type () -> () (build a wasm32-wasip1 command module)".into()),
    }
    if !matches!(module.get_export("memory"), Some(ExternType::Memory(_))) {
        return Err("missing export `memory`".into());
    }
    Ok(())
}

/// Validate a bot module, limit its stack to `stack_limit` units (`stack`), compile it and check its imports
/// and exports.
fn compile<G: Game>(env: &HostEnv, wasm: &[u8], stack_limit: u32) -> Result<Module> {
    wt(Module::validate(&env.engine, wasm)).context("invalid wasm")?;
    let limited = stack::instrument(wasm, stack_limit).map_err(|e| anyhow!("cannot limit its stack: {e}"))?;
    let module = wt(Module::new(&env.engine, &limited)).context("invalid wasm after limiting its stack")?;
    check_module::<G>(&module).map_err(|e| anyhow!(e))?;
    Ok(module)
}

/// Compile (or fetch from the process-wide cache) and validate a bot module. Returns it with its sha256.
fn load_module<G: Game>(env: &HostEnv, bot: &BotSpec, stack_limit: u32) -> Result<(Module, String)> {
    let sha = sha256_hex(&bot.wasm);
    let key = (TypeId::of::<G>(), sha.clone(), stack_limit);
    if let Some(m) = env.modules.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return Ok((m.clone(), sha));
    }
    let module = compile::<G>(env, &bot.wasm, stack_limit).map_err(|e| anyhow!("bot `{}`: {e:#}", bot.name))?;
    let mut cache = env.modules.lock().unwrap_or_else(|e| e.into_inner());
    if cache.len() >= MODULE_CACHE_ENTRIES {
        cache.clear();
    }
    cache.insert(key, module.clone());
    Ok((module, sha))
}

/// Validate a bot of game `G` without running it: compiles it as a match would and checks imports/exports.
pub fn check_wasm<G: Game>(wasm: &[u8]) -> Result<()> {
    compile::<G>(host()?, wasm, MAX_STACK_UNITS).map(drop)
}

fn milli(mult: f64) -> Result<u64> {
    if !(mult.is_finite() && (0.001..=1000.0).contains(&mult)) {
        bail!("fuel multiplier {mult} is out of range (0.001 ..= 1000)");
    }
    Ok((mult * 1000.0).round() as u64)
}

/// The fuel a unit gets this tick: engine budget times the language multiplier (in 1/1000), at least 1.
pub fn scaled_budget(base: u64, fuel_multiplier: f64) -> Result<u64> {
    Ok(scale(base, milli(fuel_multiplier)?))
}

fn scale(base: u64, milli: u64) -> u64 {
    ((base as u128 * milli as u128 / 1000).min((u64::MAX / 4) as u128) as u64).max(1)
}

/// Drives some units from outside the runner (a human at a keyboard, a test script) instead of their team's
/// wasm bot. A driven unit acts on the game through the same calls its bot's host calls make, at its place in
/// the turn order, so the game validates it the same way and the replay records it the same way.
pub trait Driver<G> {
    /// True if this unit is always driven here and never runs its team's bot. Asked once per unit before
    /// tick 0. A team whose units are all driven needs no module: its `BotSpec::wasm` is not loaded and the
    /// replay header gives it an empty sha256.
    fn drives(&self, unit: u32, team: i32) -> bool;
    /// Sees the match before the first tick and after every step. May block (a human thinking, a tick
    /// clock). Returning false stops the match there; it is then recorded as unfinished.
    fn observe(&mut self, game: &G) -> bool;
    /// Offered every unit's turn, at its place in the turn order. Returns true if it took the turn (made the
    /// unit's calls on `game`, or chose to make none): the unit's bot then does not run this tick and
    /// resumes where it was on a later one. The answer is ignored for units `drives` claimed, which never run
    /// a bot.
    fn turn(&mut self, unit: u32, game: &mut G) -> bool;
}

/// No unit is driven from outside: every unit runs its team's bot.
struct Bots;

impl<G> Driver<G> for Bots {
    fn drives(&self, _unit: u32, _team: i32) -> bool {
        false
    }
    fn observe(&mut self, _game: &G) -> bool {
        true
    }
    fn turn(&mut self, _unit: u32, _game: &mut G) -> bool {
        false
    }
}

/// The module of each team and its sha256, loaded only if one of the team's units runs it (not driven).
fn load_team_modules<G: Game>(
    env: &HostEnv,
    bots: &[BotSpec; 2],
    teams: &[i32],
    driven: &[bool],
    stack_limit: u32,
) -> Result<([Option<Module>; 2], [String; 2])> {
    let mut modules = [None, None];
    let mut shas = [String::new(), String::new()];
    for t in 0..2 {
        if (0..teams.len()).any(|u| !driven[u] && teams[u] == t as i32) {
            let (module, sha) = load_module::<G>(env, &bots[t], stack_limit)?;
            modules[t] = Some(module);
            shas[t] = sha;
        }
    }
    Ok((modules, shas))
}

/// The header of a match about to start, of `units` units in two teams; `ReplayWriter::finish` writes its
/// result.
fn header<G: Game>(
    rules: Option<HeaderRules>,
    ruleset_hash: &str,
    scenario_hash: &str,
    scenario: &str,
    seed: u64,
    bots: [BotInfo; 2],
    units: u32,
) -> Header {
    Header {
        engine_version: G::ENGINE_VERSION.to_string(),
        ruleset_hash: ruleset_hash.to_string(),
        scenario_hash: scenario_hash.to_string(),
        scenario: scenario.to_string(),
        seed,
        wasmtime_version: WASMTIME_VERSION.to_string(),
        abi_version: G::ABI_VERSION,
        bots,
        result: MatchResult { winner: None, score: [0, 0], ticks: 0, finished: false },
        team_size: units / 2,
        redacted: [false, false],
        rules,
    }
}

pub fn run_match<G: Game>(cfg: MatchConfig<G>) -> Result<MatchOutput> {
    run_driven(cfg, &mut Bots)
}

/// `run_match` with some units driven by `driver` instead of their bots (see `Driver`).
pub fn run_driven<G: Game>(cfg: MatchConfig<G>, driver: &mut dyn Driver<G>) -> Result<MatchOutput> {
    let env = host()?;
    let linker = linker::<G>(env)?;
    let scenario_hash = hash_hex(G::scenario_hash(&cfg.scenario).map_err(|e| anyhow!(e))?);
    let limits = cfg.rules.limits();
    // Each team's allowances: its language's row, the fuel multiplier unless the run overrides it.
    let rows = [limits.language(&cfg.bots[0].language), limits.language(&cfg.bots[1].language)];
    let fuel_milli = |t: usize| match cfg.bots[t].fuel_override {
        Some(m) => milli(m),
        None => Ok(rows[t].fuel_milli as u64),
    };
    let mults = [fuel_milli(0)?, fuel_milli(1)?];
    let stack_limit = limits.stack_limit;
    if stack_limit > MAX_STACK_UNITS {
        bail!("rules: stack_limit {stack_limit} is above what this runner supports ({MAX_STACK_UNITS})");
    }
    let ruleset_hash = hash_hex(Rules::hash(&cfg.rules));
    // Read before the rules move into the game.
    let header_rules = HeaderRules::of(&cfg.rules);
    // Each team's linear memory cap per unit (`memory_bytes` times its language's row).
    let memory_limit = rows.clone().map(|r| usize::try_from(r.memory_cap(limits.memory_bytes)).unwrap_or(usize::MAX));
    let game = Arc::new(Mutex::new(G::new(cfg.rules, &cfg.scenario, cfg.seed).map_err(|e| anyhow!(e))?));
    let n = lock(&game).unit_count();
    let teams: Vec<i32> = (0..n).map(|u| lock(&game).unit_team(u)).collect();
    let driven: Vec<bool> = (0..n).map(|u| driver.drives(u, teams[u as usize])).collect();
    let (modules, shas) = load_team_modules::<G>(env, &cfg.bots, &teams, &driven, stack_limit)?;

    let bot_info = |i: usize| BotInfo {
        name: cfg.bots[i].name.clone(),
        sha256: shas[i].clone(),
        // what was actually applied
        fuel_multiplier: mults[i] as f64 / 1000.0,
        language: cfg.bots[i].language.clone(),
        memory_multiplier: rows[i].memory_milli as f64 / 1000.0,
    };
    let bots = [bot_info(0), bot_info(1)];
    let header = header::<G>(header_rules, &ruleset_hash, &scenario_hash, &cfg.scenario, cfg.seed, bots, n);
    let mut writer = ReplayWriter::new(header);

    let mut units: Vec<UnitStats> = Vec::with_capacity(n as usize);
    let mut vms: Vec<Option<UnitVm<G>>> = Vec::with_capacity(n as usize);
    let mut logs: Vec<Vec<u8>> = vec![Vec::new(); n as usize];
    let mut faults: Vec<Fault> = Vec::new();

    // Records a fault at the current point of the current tick, in the replay and in the game.
    let fault = |unit: u32,
                     reason: String,
                     vm: Option<UnitVm<G>>,
                     writer: &mut ReplayWriter,
                     units: &mut Vec<UnitStats>,
                     logs: &mut Vec<Vec<u8>>,
                     faults: &mut Vec<Fault>| {
        let mut g = lock(&game);
        // Inputs accepted so far stay ahead of the fault in the replay, exactly as they happened.
        writer.inputs(g.take_recorded());
        writer.fault(unit);
        g.fault(unit);
        let tick = g.tick();
        drop(g);
        let note = format!("[ibc] unit {unit} faulted at tick {tick}: {reason}");
        let team = units[unit as usize].team as usize;
        writer.record(team, Record::Log { unit, text: format!("{note}\n").into_bytes() });
        logs[unit as usize] = match vm {
            Some(vm) => vm.finish(Some(&note)),
            None => format!("{note}\n").into_bytes(),
        };
        units[unit as usize].faulted = true;
        faults.push(Fault { unit, team: units[unit as usize].team, tick, reason });
    };

    for unit in 0..n {
        let team = teams[unit as usize];
        // The replay files private data by this numbering (`Header::team_size`).
        if n % 2 != 0 || team != (unit >= n / 2) as i32 {
            bail!("game reported team {team} for unit {unit} of {n}: teams are the first and second half of the ids");
        }
        units.push(UnitStats { team, ..Default::default() });
        let module = match &modules[team as usize] {
            Some(m) if !driven[unit as usize] => m,
            _ => {
                vms.push(None);
                continue;
            }
        };
        match UnitVm::new(
            &env.engine,
            linker,
            module,
            game.clone(),
            unit,
            cfg.seed,
            cfg.log_limit,
            memory_limit[team as usize],
            stack_limit,
        ) {
            Ok(vm) => vms.push(Some(vm)),
            Err(reason) => {
                vms.push(None);
                fault(unit, reason, None, &mut writer, &mut units, &mut logs, &mut faults);
            }
        }
    }

    let mut frames = cfg.frames.then(|| vec![lock(&game).frame_json()]);
    let mut team_fuel = [TeamFuel::default(), TeamFuel::default()];
    let mut final_hash = lock(&game).state_hash();
    let mut go_on = driver.observe(&lock(&game));
    // Bytes of each unit's log already recorded in the replay.
    let mut log_seen: Vec<usize> = vec![0; n as usize];

    loop {
        let order = {
            let g = lock(&game);
            if !go_on || g.finished() || cfg.max_ticks.is_some_and(|m| writer.ticks() >= m) {
                break;
            }
            g.turn_order()
        };
        let mut tick_fuel = [0u64; 2];
        for unit in order {
            if driver.turn(unit, &mut lock(&game)) || driven[unit as usize] {
                continue;
            }
            let Some(vm) = vms.get_mut(unit as usize).and_then(|v| v.as_mut()) else { continue };
            let team = units[unit as usize].team as usize;
            let budget = scale(lock(&game).fuel_budget(unit), mults[team]);
            let turn = vm.run_turn(budget);
            let text = vm.log_since(log_seen[unit as usize]);
            log_seen[unit as usize] += text.len();
            if !text.is_empty() {
                writer.record(team, Record::Log { unit, text });
            }
            let out_of_fuel = matches!(turn.end, TurnEnd::OutOfFuel);
            writer.record(team, Record::Fuel { unit, used: turn.used, out_of_fuel });

            let s = &mut units[unit as usize];
            s.fuel_used += turn.used;
            s.fuel_granted += budget;
            s.turns += 1;
            s.max_turn = s.max_turn.max(turn.used);
            tick_fuel[team] += turn.used;
            match turn.end {
                TurnEnd::Yielded => {}
                TurnEnd::OutOfFuel => s.out_of_fuel_turns += 1,
                TurnEnd::Fault(reason) => {
                    let vm = vms[unit as usize].take();
                    fault(unit, reason, vm, &mut writer, &mut units, &mut logs, &mut faults);
                }
            }
        }
        for t in 0..2 {
            team_fuel[t].max_per_tick = team_fuel[t].max_per_tick.max(tick_fuel[t]);
        }
        let mut g = lock(&game);
        writer.inputs(g.take_recorded());
        writer.draws(g.take_debug());
        g.step();
        let hashes = g.state_hashes();
        final_hash = hashes.combined();
        writer.end_tick(hashes);
        if let Some(f) = frames.as_mut() {
            f.push(g.frame_json());
        }
        go_on = driver.observe(&g);
    }

    for (unit, vm) in vms.into_iter().enumerate() {
        if let Some(vm) = vm {
            logs[unit] = vm.finish(None);
        }
    }

    let g = lock(&game);
    let result = MatchResult { winner: g.winner(), score: g.score(), ticks: writer.ticks(), finished: g.finished() };
    let game_summary: serde_json::Value = serde_json::from_str(&g.summary_json()).unwrap_or(serde_json::Value::Null);
    drop(g);

    for s in &units {
        let f = &mut team_fuel[s.team as usize];
        f.total += s.fuel_used;
        f.granted += s.fuel_granted;
        f.turns += s.turns;
        f.out_of_fuel_turns += s.out_of_fuel_turns;
        f.max_unit_turn = f.max_unit_turn.max(s.max_turn);
    }
    let replay = writer.finish(result.clone());
    let replay_bytes = replay.encode();
    let replay_sha256 = sha256_hex(&replay_bytes);
    for (t, f) in team_fuel.iter_mut().enumerate() {
        f.set_turn_percentiles(&replay, t);
    }
    let team = |i: usize| TeamSummary {
        name: replay.header.bots[i].name.clone(),
        wasm_sha256: replay.header.bots[i].sha256.clone(),
        fuel_multiplier: replay.header.bots[i].fuel_multiplier,
        language: replay.header.bots[i].language.clone(),
        memory_multiplier: replay.header.bots[i].memory_multiplier,
        fuel: team_fuel[i].clone(),
        faults: faults.iter().filter(|f| f.team == i as i32).count() as u32,
    };
    let summary = Summary {
        outcome: Summary::outcome_of(&result).to_string(),
        winner: result.winner,
        score: result.score,
        ticks: result.ticks,
        teams: [team(0), team(1)],
        faults,
        seed: cfg.seed,
        engine_version: G::ENGINE_VERSION.to_string(),
        wasmtime_version: WASMTIME_VERSION.to_string(),
        abi_version: G::ABI_VERSION,
        ruleset_hash,
        scenario_hash,
        final_state_hash: hash_hex(final_hash),
        replay_sha256,
        game: game_summary,
    };
    Ok(MatchOutput { replay, replay_bytes, summary, logs, frames, units })
}
