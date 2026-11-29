//! The `.ibcr` byte format (version 3):
//!
//! ```text
//! "IBCR"                      4 bytes magic
//! format version              u32 little-endian (3)
//! DEFLATE(payload)            raw deflate stream (no zlib header)
//!
//! payload = header JSON (one line, serde_json of `Header`) '\n' body
//! body    = varint tick_count, then per tick:
//!             varint event_count, then per event one of
//!               0x00 Input    varint unit, varint len, bytes   (public: every view keeps it)
//!               0x01 Input    varint unit, varint len, bytes   (private to the unit's team)
//!               0x02 Fault    varint unit          (the bot of this unit crashed at this point of the tick)
//!             world hash after the step, u64 little-endian
//!             then for team A and team B, unless the header marks the team redacted:
//!               memory hash after the step, u64 little-endian
//!               varint record_count, then per record one of
//!                 0x00 Log    varint unit, varint len, bytes
//!                 0x01 Fuel   varint unit, varint used, u8 out_of_fuel (0 or 1)
//!                 0x02 Draw   varint unit, varint kind, zigzag x0, y0, x1, y1, varint color
//! ```
//!
//! An input's bytes are the game's (`Game::take_recorded`); nothing here reads them. Versions 1 and 2 are not
//! read: their events were the shooter's actions and memory writes in a layout of their own, and version 1
//! has one combined state hash per tick, which cannot be split. Re-run the match.

use crate::{Event, Header, Record, Replay, TickRecord, FORMAT_VERSION, MAGIC};
use ibc_game::wire::{put_varint, put_zigzag, Reader};

fn put_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    put_varint(out, bytes.len() as u64);
    out.extend_from_slice(bytes);
}

fn put_event(out: &mut Vec<u8>, e: &Event) {
    match e {
        Event::Input { unit, private, data } => {
            out.push(*private as u8);
            put_varint(out, *unit as u64);
            put_bytes(out, data);
        }
        Event::Fault(unit) => {
            out.push(2);
            put_varint(out, *unit as u64);
        }
    }
}

fn get_event(r: &mut Reader) -> Result<Event, String> {
    Ok(match r.byte()? {
        t @ (0 | 1) => Event::Input { unit: r.u32()?, private: t == 1, data: r.bytes()?.to_vec() },
        2 => Event::Fault(r.u32()?),
        t => return Err(format!("unknown event tag {t}")),
    })
}

fn put_record(out: &mut Vec<u8>, rec: &Record) {
    match rec {
        Record::Log { unit, text } => {
            out.push(0);
            put_varint(out, *unit as u64);
            put_bytes(out, text);
        }
        Record::Fuel { unit, used, out_of_fuel } => {
            out.push(1);
            put_varint(out, *unit as u64);
            put_varint(out, *used);
            out.push(*out_of_fuel as u8);
        }
        Record::Draw((unit, kind, x0, y0, x1, y1, color)) => {
            out.push(2);
            put_varint(out, *unit as u64);
            put_varint(out, *kind as u64);
            for v in [x0, y0, x1, y1] {
                put_zigzag(out, *v);
            }
            put_varint(out, *color as u64);
        }
    }
}

fn get_record(r: &mut Reader) -> Result<Record, String> {
    Ok(match r.byte()? {
        0 => Record::Log { unit: r.u32()?, text: r.bytes()?.to_vec() },
        1 => {
            let (unit, used) = (r.u32()?, r.varint()?);
            let out_of_fuel = match r.byte()? {
                0 => false,
                1 => true,
                b => return Err(format!("bad out_of_fuel flag {b}")),
            };
            Record::Fuel { unit, used, out_of_fuel }
        }
        2 => Record::Draw((r.u32()?, r.u32()?, r.zigzag()?, r.zigzag()?, r.zigzag()?, r.zigzag()?, r.u32()?)),
        t => return Err(format!("unknown record tag {t}")),
    })
}

/// Decoded lengths are attacker-controlled: never pre-allocate more than this many entries.
const PREALLOC_CAP: usize = 1 << 16;

fn get_tick(r: &mut Reader, redacted: [bool; 2]) -> Result<TickRecord, String> {
    let ne = r.varint()? as usize;
    let mut t = TickRecord { events: Vec::with_capacity(ne.min(PREALLOC_CAP)), ..Default::default() };
    for _ in 0..ne {
        t.events.push(get_event(r)?);
    }
    t.hashes.world = r.u64_le()?;
    for team in (0..2).filter(|&team| !redacted[team]) {
        t.hashes.memory[team] = r.u64_le()?;
        let nr = r.varint()? as usize;
        t.private[team].reserve(nr.min(PREALLOC_CAP));
        for _ in 0..nr {
            t.private[team].push(get_record(r)?);
        }
    }
    Ok(t)
}

fn get_body(body: &[u8], redacted: [bool; 2]) -> Result<Vec<TickRecord>, String> {
    let mut r = Reader::new(body);
    let n = r.varint()? as usize;
    let mut ticks = Vec::with_capacity(n.min(PREALLOC_CAP));
    for _ in 0..n {
        ticks.push(get_tick(&mut r, redacted)?);
    }
    if !r.is_done() {
        return Err("trailing bytes".into());
    }
    Ok(ticks)
}

impl Replay {
    pub fn encode(&self) -> Vec<u8> {
        let redacted = self.header.redacted;
        let mut payload = serde_json::to_vec(&self.header).expect("header serializes");
        payload.push(b'\n');
        put_varint(&mut payload, self.ticks.len() as u64);
        for t in &self.ticks {
            put_varint(&mut payload, t.events.len() as u64);
            for e in &t.events {
                put_event(&mut payload, e);
            }
            payload.extend_from_slice(&t.hashes.world.to_le_bytes());
            for team in (0..2).filter(|&team| !redacted[team]) {
                payload.extend_from_slice(&t.hashes.memory[team].to_le_bytes());
                put_varint(&mut payload, t.private[team].len() as u64);
                for rec in &t.private[team] {
                    put_record(&mut payload, rec);
                }
            }
        }
        let mut out = Vec::with_capacity(payload.len() / 3 + 16);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
        out.extend_from_slice(&miniz_oxide::deflate::compress_to_vec(&payload, 8));
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Replay, String> {
        if bytes.len() < 8 || &bytes[..4] != MAGIC {
            return Err("not an .ibcr replay (bad magic)".into());
        }
        let version = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
        if version != FORMAT_VERSION {
            let hint = if version < FORMAT_VERSION { "; re-run the match to record a new one" } else { "" };
            return Err(format!(
                "unsupported replay format version {version} (this build reads {FORMAT_VERSION}){hint}"
            ));
        }
        let payload = miniz_oxide::inflate::decompress_to_vec_with_limit(&bytes[8..], 1 << 30)
            .map_err(|e| format!("replay is corrupt (inflate: {e})"))?;
        let nl = payload.iter().position(|&b| b == b'\n').ok_or("replay is corrupt (no header line)")?;
        let header: Header =
            serde_json::from_slice(&payload[..nl]).map_err(|e| format!("replay header is invalid: {e}"))?;
        if header.team_size == 0 {
            return Err("replay header is invalid: team_size is 0".into());
        }
        let ticks = get_body(&payload[nl + 1..], header.redacted).map_err(|e| format!("replay body: {e}"))?;
        Ok(Replay { header, ticks })
    }
}
