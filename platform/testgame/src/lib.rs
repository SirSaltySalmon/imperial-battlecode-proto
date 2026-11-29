//! The smallest deterministic game behind `ibc_game::Game`, for the platform's own tests: the runner, the
//! replay container and the coordinator play it instead of a real game, so a fork that deletes the shooter
//! keeps them. It has one of each thing those tests drive through the seam, under its own import module and
//! versions, so a test that passes on it assumes nothing of the shooter.
//!
//! Two teams of `units` units stand on a line `width` long (the scenario: `width = <n>`, or nothing for
//! `DEFAULT_WIDTH`), each at a place drawn from the seed. Unit ids are team A's, then team B's; every tick
//! the units take their turns in a fixed order, A0, B0, A1, B1, and so on. A unit's bot may call (`calls`):
//!
//! * `tick()`, the tick being played;
//! * `read(unit, ptr, cap)`, a unit's record (place, team, faulted) written to guest memory;
//! * `push(delta)`, a move of at most `max_step` along the line: a public input;
//! * `stash(off, ptr, len)`, guest bytes written into its team's memory: a private input, which changes
//!   nothing but that team's memory hash;
//! * `draw(kind, x0, y0, x1, y1, color)`, a debug drawing.
//!
//! A unit gets `fuel` a tick, `burst_x` times as much every `burst_every` ticks from tick 0, so the runner
//! sees budgets that change by large factors. After every tick each unit that is not faulted and stands on
//! the far half of the line from its team's end (the upper half for team A) scores a point for its team.
//! The match ends after `ticks` ticks, won by the higher score. A faulted unit stays where it is, scores
//! nothing and has every input refused.

mod calls;
mod rules;
#[cfg(test)]
mod tests;

pub use calls::{FUEL_DRAW, FUEL_PUSH, FUEL_READ, FUEL_STASH, FUEL_TICK, RECORD};
pub use rules::{TestRules, LIMITS_RULES, MATCH_RULES};

use ibc_game::wire::{put_varint, put_zigzag, Reader};
use ibc_game::{DebugDraw, Fnv, Game, HostCall, RecordedInput, StateHashes};
use std::fmt::Display;

/// What the host calls return. Errors are negative, so `read` can return a length.
pub const OK: i32 = 0;
pub const ERR_BAD_ARG: i32 = -1;
pub const ERR_TOO_SMALL: i32 = -2;
pub const ERR_BAD_PTR: i32 = -3;
/// The game does not take this input here: a push past `max_step`, or any input of a faulted unit.
pub const ERR_REFUSED: i32 = -4;

/// The length of the line of a scenario that does not give one.
pub const DEFAULT_WIDTH: i32 = 100;

/// An input of the test game, as a replay records it (`RecordedInput::data`):
///
/// ```text
/// Push   0x00, zigzag delta                (public)
/// Stash  0x01, varint off, then the bytes  (private to the unit's team)
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Input {
    Push(i32),
    Stash(u32, Vec<u8>),
}

impl Input {
    pub fn is_private(&self) -> bool {
        matches!(self, Input::Stash(..))
    }

    /// This input of `unit`, encoded.
    pub fn record(self, unit: u32) -> RecordedInput {
        let private = self.is_private();
        let mut data = Vec::new();
        match self {
            Input::Push(delta) => {
                data.push(0);
                put_zigzag(&mut data, delta);
            }
            Input::Stash(off, bytes) => {
                data.push(1);
                put_varint(&mut data, off as u64);
                data.extend_from_slice(&bytes);
            }
        }
        RecordedInput {
            unit,
            private,
            data,
        }
    }

    /// The input that `record` encoded as `data`.
    pub fn decode(data: &[u8]) -> Result<Input, String> {
        let mut r = Reader::new(data);
        let input = match r.byte()? {
            0 => Input::Push(r.zigzag()?),
            1 => Input::Stash(r.u32()?, r.rest().to_vec()),
            t => return Err(format!("unknown input tag {t}")),
        };
        if !r.is_done() {
            return Err("trailing bytes after a push".into());
        }
        Ok(input)
    }
}

pub struct TestGame {
    rules: TestRules,
    width: i32,
    tick: u32,
    /// Place on the line and faulted flag of every unit, by id.
    pos: Vec<i32>,
    faulted: Vec<bool>,
    score: [i32; 2],
    /// Each team's memory: what its private inputs write.
    memory: [Vec<u8>; 2],
    recorded: Vec<RecordedInput>,
    debug: Vec<DebugDraw>,
}

impl TestGame {
    /// Move `unit` by `delta` along the line, stopping at its ends.
    pub fn push(&mut self, unit: u32, delta: i32) -> i32 {
        let code = self.apply_push(unit, delta);
        self.record(unit, code, || Input::Push(delta))
    }

    /// Write `bytes` into the memory of `unit`'s team at `off`. `ERR_BAD_ARG` if they do not fit. Nothing
    /// is copied for a refused write.
    pub fn stash(&mut self, unit: u32, off: u32, bytes: &[u8]) -> i32 {
        let code = self.apply_stash(unit, off, bytes);
        self.record(unit, code, || Input::Stash(off, bytes.to_vec()))
    }

    /// Append the record of `unit` to `out`: its place, team and faulted flag (0 or 1), each an i32 in
    /// little-endian order (`RECORD` bytes).
    pub fn read(&self, unit: u32, out: &mut Vec<u8>) -> i32 {
        let Some(&pos) = self.pos.get(unit as usize) else {
            return ERR_BAD_ARG;
        };
        for v in [
            pos,
            self.unit_team(unit),
            self.faulted[unit as usize] as i32,
        ] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        OK
    }

    /// A debug drawing. Never part of the state.
    pub fn draw(&mut self, draw: DebugDraw) -> i32 {
        self.debug.push(draw);
        OK
    }

    /// Record the input of `unit` if the game took it (`code` is `OK`), and return `code`.
    fn record(&mut self, unit: u32, code: i32, input: impl FnOnce() -> Input) -> i32 {
        if code == OK {
            self.recorded.push(input().record(unit));
        }
        code
    }

    /// `OK` if `unit` may make an input, else why not: it does not exist, or it faulted.
    fn live(&self, unit: u32) -> i32 {
        match self.faulted.get(unit as usize) {
            None => ERR_BAD_ARG,
            Some(true) => ERR_REFUSED,
            Some(false) => OK,
        }
    }

    fn apply_push(&mut self, unit: u32, delta: i32) -> i32 {
        let live = self.live(unit);
        if live != OK {
            return live;
        }
        if delta.unsigned_abs() > self.rules.max_step {
            return ERR_REFUSED;
        }
        let p = &mut self.pos[unit as usize];
        *p = (*p + delta).clamp(0, self.width - 1);
        OK
    }

    fn apply_stash(&mut self, unit: u32, off: u32, bytes: &[u8]) -> i32 {
        let live = self.live(unit);
        if live != OK {
            return live;
        }
        let (team, at) = (self.unit_team(unit) as usize, off as usize);
        let Some(dst) = self.memory[team].get_mut(at..at.saturating_add(bytes.len())) else {
            return ERR_BAD_ARG;
        };
        dst.copy_from_slice(bytes);
        OK
    }
}

/// The line length of a scenario.
fn width(scenario: &str) -> Result<i32, String> {
    let lines = rules::lines(scenario)?;
    rules::only(&lines, &["width"])?;
    if lines.is_empty() {
        return Ok(DEFAULT_WIDTH);
    }
    Ok(rules::int(&lines, "width", 2..=1_000_000)? as i32)
}

/// Where `unit` starts: splitmix64 of the seed and the unit id.
fn start(seed: u64, unit: u32, width: i32) -> i32 {
    let mut z = seed ^ (unit as u64 + 1).wrapping_mul(0x9e3779b97f4a7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
    ((z ^ (z >> 31)) % width as u64) as i32
}

/// A JSON array of `items`.
fn list<T: Display>(items: impl IntoIterator<Item = T>) -> String {
    let items: Vec<String> = items.into_iter().map(|v| v.to_string()).collect();
    format!("[{}]", items.join(","))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

impl Game for TestGame {
    const ENGINE_VERSION: &'static str = "testgame-1";
    const ABI_VERSION: u32 = 7;
    const IMPORT_MODULE: &'static str = "testgame";
    const OK: i32 = OK;
    const ERR_BAD_PTR: i32 = ERR_BAD_PTR;
    const FUEL_IOV: u64 = 7;
    const FUEL_RANDOM: u64 = 3;

    type Rules = TestRules;

    fn scenario_hash(text: &str) -> Result<u64, String> {
        let mut h = Fnv::new();
        h.i32(width(text)?);
        Ok(h.finish())
    }

    fn new(rules: TestRules, scenario: &str, seed: u64) -> Result<TestGame, String> {
        let width = width(scenario)?;
        let n = 2 * rules.units;
        let memory = vec![0; rules.memory as usize];
        Ok(TestGame {
            width,
            tick: 0,
            pos: (0..n).map(|u| start(seed, u, width)).collect(),
            faulted: vec![false; n as usize],
            score: [0, 0],
            memory: [memory.clone(), memory],
            recorded: Vec::new(),
            debug: Vec::new(),
            rules,
        })
    }

    fn host_calls() -> &'static [HostCall<TestGame>] {
        &calls::HOST_CALLS
    }

    fn unit_count(&self) -> u32 {
        self.pos.len() as u32
    }

    fn unit_team(&self, unit: u32) -> i32 {
        (unit >= self.rules.units) as i32
    }

    fn turn_order(&self) -> Vec<u32> {
        let a = self.rules.units;
        (0..a).flat_map(|i| [i, a + i]).collect()
    }

    fn fuel_budget(&self, _unit: u32) -> u64 {
        match self.tick % self.rules.burst_every {
            0 => self.rules.fuel * self.rules.burst_x,
            _ => self.rules.fuel,
        }
    }

    fn tick(&self) -> u32 {
        self.tick
    }

    fn step(&mut self) {
        let half = self.width / 2;
        for unit in 0..self.unit_count() {
            let (u, team) = (unit as usize, self.unit_team(unit));
            let far = (self.pos[u] >= half) == (team == 0);
            if far && !self.faulted[u] {
                self.score[team as usize] += 1;
            }
        }
        self.tick += 1;
    }

    fn finished(&self) -> bool {
        self.tick >= self.rules.ticks
    }

    fn winner(&self) -> Option<i32> {
        let [a, b] = self.score;
        (self.finished() && a != b).then_some((b > a) as i32)
    }

    fn score(&self) -> [i32; 2] {
        self.score
    }

    fn state_hash(&self) -> u64 {
        self.state_hashes().combined()
    }

    fn state_hashes(&self) -> StateHashes {
        let mut world = Fnv::new();
        world.u64(self.tick as u64);
        for (&pos, &faulted) in self.pos.iter().zip(&self.faulted) {
            world.i32(pos);
            world.i32(faulted as i32);
        }
        for s in self.score {
            world.i32(s);
        }
        let memory = |team: usize| {
            let mut h = Fnv::new();
            h.bytes(&self.memory[team]);
            h.finish()
        };
        StateHashes {
            world: world.finish(),
            memory: [memory(0), memory(1)],
        }
    }

    fn take_recorded(&mut self) -> Vec<RecordedInput> {
        std::mem::take(&mut self.recorded)
    }

    fn apply_recorded(&mut self, unit: u32, private: bool, data: &[u8]) -> Result<(), String> {
        let input = Input::decode(data)?;
        if private != input.is_private() {
            return Err(match input {
                Input::Push(_) => "a push recorded as private".into(),
                Input::Stash(..) => "a stash recorded as public".into(),
            });
        }
        let code = match &input {
            Input::Push(delta) => self.apply_push(unit, *delta),
            Input::Stash(off, bytes) => self.apply_stash(unit, *off, bytes),
        };
        match code {
            OK => Ok(()),
            e => Err(format!(
                "refused with error {e} where it was recorded as accepted"
            )),
        }
    }

    /// A push is `["push", delta]`, a stash `["stash", off, "hex bytes"]`.
    fn recorded_json(data: &[u8]) -> Result<String, String> {
        Ok(match Input::decode(data)? {
            Input::Push(delta) => format!("[\"push\",{delta}]"),
            Input::Stash(off, bytes) => format!("[\"stash\",{off},\"{}\"]", hex(&bytes)),
        })
    }

    fn fault(&mut self, unit: u32) {
        if let Some(f) = self.faulted.get_mut(unit as usize) {
            *f = true;
        }
    }

    fn take_debug(&mut self) -> Vec<DebugDraw> {
        std::mem::take(&mut self.debug)
    }

    fn frame_json(&self) -> String {
        let [a, b] = self.score;
        format!(
            "{{\"tick\":{},\"pos\":{},\"faulted\":{},\"score\":[{a},{b}]}}",
            self.tick,
            list(&self.pos),
            list(&self.faulted)
        )
    }

    fn summary_json(&self) -> String {
        let [a, b] = self.score;
        let faulted = self.faulted.iter().filter(|&&f| f).count();
        format!("{{\"score\":[{a},{b}],\"faulted\":{faulted}}}")
    }
}
