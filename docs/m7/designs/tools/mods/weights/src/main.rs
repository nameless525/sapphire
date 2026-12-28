// A typed, two-row D36 fixture. One "ron <record>" or "json <record>" per line.
// The trace is diagnostic only. No overlay or sampler is published.
use serde::{Deserialize, Serialize};
use std::io::{self, BufRead};

const SCALE: i128 = 1 << 16;
const MAX: i128 = u32::MAX as i128;

#[derive(Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Table {
    silver_powder: u32,
    salt: u32,
    edits: Vec<Edit>,
}

#[derive(Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
enum Edit {
    ModifyWeightMul { key: String, mul: f64 },
    ModifyWeightAdd { key: String, add: f64 },
}

impl Edit {
    fn number(&self) -> f64 {
        match self {
            Self::ModifyWeightMul { mul, .. } => *mul,
            Self::ModifyWeightAdd { add, .. } => *add,
        }
    }
}

fn trace(table: &Table) -> String {
    let mut w = i128::from(table.silver_powder);
    let total_ok = |w: i128| w + i128::from(table.salt) <= MAX + 1;
    if !total_ok(w) {
        return "base total".into();
    }
    if table.edits.is_empty() {
        return "empty".into();
    }
    let mut fields = Vec::new();
    for edit in &table.edits {
        let (key, lo, hi) = match edit {
            Edit::ModifyWeightMul { key, .. } => (key, 0, MAX),
            Edit::ModifyWeightAdd { key, .. } => (key, i32::MIN as i128, i32::MAX as i128),
        };
        if key != "silver_powder" {
            return "unknown key".into();
        }
        let x = edit.number();
        if !x.is_finite() {
            return "nonfinite".into();
        }
        fields.push(format!("{:016x}", x.to_bits()));
        if !(lo as f64 / SCALE as f64..=hi as f64 / SCALE as f64).contains(&x) {
            fields.push("operand range".into());
            return fields.join(" ");
        }
        let raw = (x * SCALE as f64).round_ties_even() as i128;
        fields.push(raw.to_string());
        // u32 × u32 fits in i128, including the subsequently rejected products.
        let exact = match edit {
            Edit::ModifyWeightMul { .. } => w * raw,
            Edit::ModifyWeightAdd { .. } => w * SCALE + raw,
        };
        if !(0..=MAX * SCALE).contains(&exact) {
            fields.push("result range".into());
            return fields.join(" ");
        }
        w = exact / SCALE;
        let half = SCALE / 2;
        let rem = exact % SCALE;
        if rem > half || (rem == half && w % 2 == 1) {
            w += 1;
        }
        fields.push(w.to_string());
    }
    fields.push(if total_ok(w) { "ok" } else { "final total" }.into());
    fields.join(" ")
}

fn probe(line: &str) -> Result<String, Box<dyn std::error::Error>> {
    let table: Table = match line.split_once(' ') {
        Some(("ron", input)) => ron::from_str(input)?,
        Some(("json", input)) => serde_json::from_str(input)?,
        _ => return Err("expected ron or json".into()),
    };
    let result = trace(&table);
    if table.edits.iter().all(|e| e.number().is_finite()) {
        let ron: Table = ron::from_str(&ron::to_string(&table)?)?;
        let json: Table = serde_json::from_str(&serde_json::to_string(&table)?)?;
        for (format, restored) in [("ron", ron), ("json", json)] {
            // PartialEq alone misses the sign of zero.
            let changed = table
                .edits
                .iter()
                .zip(&restored.edits)
                .any(|(a, b)| a.number().to_bits() != b.number().to_bits());
            if restored != table || changed {
                return Ok(format!(
                    "{format} roundtrip changed {table:?} to {restored:?}"
                ));
            }
        }
    }
    Ok(result)
}

fn main() -> io::Result<()> {
    for line in io::stdin().lock().lines() {
        match probe(&line?) {
            Ok(trace) => println!("{trace}"),
            Err(err) => println!("parse error: {err}"),
        }
    }
    Ok(())
}
