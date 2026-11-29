//! The private part of a replay as JSON, for the viewer and `ibc replay records`.

use crate::{Event, Game, Record, Replay};
use serde_json::{json, Value};

/// One JSON object with every private record by tick, flat lists so a long match stays one cheap parse:
///
/// ```text
/// {"redacted": [false, true],
///  "logs":  [[tick, unit, "text"], ...],
///  "fuel":  [[tick, unit, used, out_of_fuel], ...],
///  "draws": [[tick, unit, kind, x0, y0, x1, y1, color], ...],
///  "mem":   [[tick, unit, ...fields], ...]}      (only with `private_inputs`)
/// ```
///
/// `mem` lists the private inputs, each with the fields `G::recorded_json` gives it (for the shooter, whose
/// private inputs are its memory writes: `scope, off, "hex bytes"`). An error if `G` cannot read one.
///
/// `tick` is the tick the bots were playing, i.e. records of tick `t` belong with frame `t` (the state the
/// bots saw), not with the frame after the step.
pub fn records_json<G: Game>(replay: &Replay, private_inputs: bool) -> Result<String, String> {
    let (mut logs, mut fuel, mut draws, mut mem) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for (tick, t) in replay.ticks.iter().enumerate() {
        for rec in t.private.iter().flatten() {
            match rec {
                Record::Log { unit, text } => logs.push(json!([tick, unit, String::from_utf8_lossy(text)])),
                Record::Fuel { unit, used, out_of_fuel } => fuel.push(json!([tick, unit, used, out_of_fuel])),
                Record::Draw((unit, kind, x0, y0, x1, y1, color)) => {
                    draws.push(json!([tick, unit, kind, x0, y0, x1, y1, color]))
                }
            }
        }
        if private_inputs {
            for e in &t.events {
                if let Event::Input { unit, private: true, data } = e {
                    let row = G::recorded_json(data)
                        .and_then(|fields| input_row(tick, *unit, &fields))
                        .map_err(|e| format!("private input of unit {unit} in tick {tick}: {e}"))?;
                    mem.push(row);
                }
            }
        }
    }
    let mut out = json!({
        "redacted": replay.header.redacted,
        "logs": logs,
        "fuel": fuel,
        "draws": draws,
    });
    if private_inputs {
        out["mem"] = Value::Array(mem);
    }
    Ok(out.to_string())
}

/// `[tick, unit, ...fields]`, where `fields` is the game's JSON array.
fn input_row(tick: usize, unit: u32, fields: &str) -> Result<Value, String> {
    let Ok(Value::Array(fields)) = serde_json::from_str(fields) else {
        return Err("the game did not describe it as a JSON array".into());
    };
    let mut row = vec![json!(tick), json!(unit)];
    row.extend(fields);
    Ok(Value::Array(row))
}
