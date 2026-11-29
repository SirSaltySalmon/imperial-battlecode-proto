//! The test game's imports of module `testgame`, beside the platform's `end_turn`, `fuel_remaining` and
//! `log`: one of each kind the runner has to get right. Every call returns `OK` (or a length) or one of
//! the negative `ERR_` codes.

use crate::{TestGame, ERR_BAD_PTR, ERR_TOO_SMALL, OK};
use ibc_game::{Game, Guest, HostCall};

/// The fee of each call, paid before its arguments are checked.
pub const FUEL_TICK: u64 = 3;
pub const FUEL_READ: u64 = 30;
pub const FUEL_PUSH: u64 = 11;
pub const FUEL_STASH: u64 = 13;
pub const FUEL_DRAW: u64 = 170;

/// Bytes of the unit record `read` writes (`TestGame::read`).
pub const RECORD: u32 = 12;

pub(crate) static HOST_CALLS: [HostCall<TestGame>; 5] = [
    HostCall {
        name: "tick",
        arity: 0,
        fuel: FUEL_TICK,
        handler: tick,
    },
    HostCall {
        name: "read",
        arity: 3,
        fuel: FUEL_READ,
        handler: read,
    },
    HostCall {
        name: "push",
        arity: 1,
        fuel: FUEL_PUSH,
        handler: push,
    },
    HostCall {
        name: "stash",
        arity: 3,
        fuel: FUEL_STASH,
        handler: stash,
    },
    HostCall {
        name: "draw",
        arity: 6,
        fuel: FUEL_DRAW,
        handler: draw,
    },
];

/// `tick() -> i32`: the tick being played.
fn tick(g: &mut TestGame, _unit: u32, _: &[i32], _: &mut Guest<'_>) -> i32 {
    g.tick() as i32
}

/// `read(unit, ptr, cap) -> i32`: the record of `unit` written to `ptr`, and its length, if it fits in `cap`
/// bytes. The record is staged in the scratch buffer, appended to what is there: a call that did not get
/// it empty would return a longer record.
fn read(g: &mut TestGame, _unit: u32, a: &[i32], guest: &mut Guest<'_>) -> i32 {
    let (unit, ptr, cap) = (a[0] as u32, a[1] as u32, a[2] as u32);
    let r = g.read(unit, guest.scratch);
    if r != OK {
        return r;
    }
    if guest.scratch.len() > cap as usize {
        return ERR_TOO_SMALL;
    }
    if !guest.memory.write(ptr, &guest.scratch[..]) {
        return ERR_BAD_PTR;
    }
    guest.scratch.len() as i32
}

/// `push(delta) -> i32`: a public input (`TestGame::push`).
fn push(g: &mut TestGame, unit: u32, a: &[i32], _: &mut Guest<'_>) -> i32 {
    g.push(unit, a[0])
}

/// `stash(off, ptr, len) -> i32`: the `len` bytes at `ptr` into the team's memory at `off`, a private input
/// (`TestGame::stash`). The pointer is checked first.
fn stash(g: &mut TestGame, unit: u32, a: &[i32], guest: &mut Guest<'_>) -> i32 {
    let (off, ptr, len) = (a[0] as u32, a[1] as u32, a[2] as u32);
    match guest.memory.get(ptr, len) {
        Some(bytes) => g.stash(unit, off, bytes),
        None => ERR_BAD_PTR,
    }
}

/// `draw(kind, x0, y0, x1, y1, color) -> i32`: a debug drawing.
fn draw(g: &mut TestGame, unit: u32, a: &[i32], _: &mut Guest<'_>) -> i32 {
    g.draw((unit, a[0] as u32, a[1], a[2], a[3], a[4], a[5] as u32))
}
