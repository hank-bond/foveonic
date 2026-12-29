//! Converts the two camera-specific recovery values to one normalized threshold.

use crate::source::{ProcessingFamily, Result};
use serde_json::{Map, Value};

const MERRILL: &str = "highlight_threshold_ev";
const QUATTRO: &str = "highlight_amount";
const THRESHOLD: &str = "highlight_threshold";

fn normalized(ev: &Value) -> Value {
    ev.as_f64()
        .map_or_else(|| ev.clone(), |ev| Value::from((ev + 2.) / 4.))
}

/// Version 2 stored both fields, even on photographs that used neither.
pub(super) fn convert(mut recipe: Value, family: Option<ProcessingFamily>) -> Result<Value> {
    let fields = recipe.as_object_mut().ok_or("expected an editing recipe")?;
    let ev = fields.remove(MERRILL).unwrap_or_default();
    let amount = fields.remove(QUATTRO).unwrap_or_default();
    for (value, range) in [(&ev, -2. ..=2.), (&amount, 0. ..=1.)] {
        if !value.is_null() && !value.as_f64().is_some_and(|number| range.contains(&number)) {
            return Err("invalid saved highlight threshold".into());
        }
    }
    let threshold = match family {
        Some(ProcessingFamily::Merrill) => normalized(&ev),
        Some(ProcessingFamily::Quattro) => amount,
        Some(ProcessingFamily::Classic) | None => Value::Null,
    };
    fields.insert(THRESHOLD.into(), threshold);
    Ok(recipe)
}

// Compare at the precision used by the control. The EV conversion can
// otherwise split equal choices such as −1.6 stops and 0.1.
fn same_choice(a: &Value, b: &Value) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(a), Some(b)) => a as f32 == b as f32,
        _ => a == b,
    }
}

/// A preset can contain both old controls. Return a second set of entries
/// only when one threshold cannot represent both saved choices.
pub fn convert_entries(
    entries: &mut Map<String, Value>,
    family: Option<&str>,
) -> Option<Map<String, Value>> {
    let ev = entries
        .remove(&format!("/{MERRILL}"))
        .as_ref()
        .map(normalized);
    let amount = entries.remove(&format!("/{QUATTRO}"));
    let key = format!("/{THRESHOLD}");
    let value = match (family, ev, amount) {
        (None, Some(m), Some(q)) if !same_choice(&m, &q) => {
            entries.insert(key.clone(), m);
            let mut copy = entries.clone();
            copy.insert(key, q);
            return Some(copy);
        }
        (Some("Quattro"), _, q) => q,
        (Some("Merrill"), m, _) => m,
        (_, m, q) => m.or(q),
    };
    if let Some(value) = value {
        entries.insert(key, value);
    }
    None
}

pub(super) fn read(bytes: &[u8]) -> Result<Value> {
    #[derive(serde::Deserialize)]
    struct Sidecar {
        format: String,
        version: u32,
        recipe: super::UniqueValue,
    }
    let old: Sidecar = serde_json::from_slice(bytes)?;
    if old.format != "foveonic-editing" || old.version != 2 {
        return Err("expected a version 2 editing sidecar".into());
    }
    Ok(old.recipe.0)
}

#[cfg(test)]
#[path = "v2_test.rs"]
mod tests;
