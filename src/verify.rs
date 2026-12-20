//! Read plan: read each register of a table and decode its value.

use crate::decode::{decode, ByteOrder, DataFormat};
use crate::protocol::{Client, FC_READ_COILS, FC_READ_DISCRETE, FC_READ_HOLDING, FC_READ_INPUT};
use serde::{Deserialize, Serialize};

fn one() -> f64 {
    1.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Check {
    pub name: String,
    /// "holding" (FC03, default), "input" (FC04), "coil" (FC01) or "discrete" (FC02)
    #[serde(default = "default_zone")]
    pub zone: String,
    pub address: u16,
    pub format: DataFormat,
    #[serde(default = "default_order")]
    pub order: ByteOrder,
    /// Registers to read (required for ascii/hex, otherwise derived from the format)
    #[serde(default)]
    pub count: Option<u16>,
    #[serde(default = "one")]
    pub scale: f64,
    #[serde(default)]
    pub offset: f64,
    /// Group name (empty = no group). Groups (name + colour) are declared on the device.
    #[serde(default)]
    pub group: String,
    /// How the address was typed (used by the "Auto" display mode).
    #[serde(default)]
    pub addr_style: crate::address::AddrMode,
    /// Unit shown after the value (V, A, °C…).
    #[serde(default)]
    pub unit: String,
    /// Show the value as bits (digital inputs/outputs packed in a register).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub bits: bool,
}

fn default_zone() -> String {
    "holding".into()
}
fn default_order() -> ByteOrder {
    ByteOrder::Abcd
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Plan {
    pub checks: Vec<Check>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CheckResult {
    pub name: String,
    pub address: u16,
    pub raw: Vec<u16>,
    pub value: Option<String>,
    pub ok: bool,
    pub detail: String,
}

impl Check {
    pub fn is_bit_zone(&self) -> bool {
        matches!(self.zone.as_str(), "coil" | "discrete")
    }

    pub fn register_count(&self) -> Result<u16, String> {
        if self.is_bit_zone() {
            return Ok(1);
        }
        match (self.format.regs(), self.count) {
            (Some(n), _) => Ok(n as u16),
            (None, Some(c)) if c > 0 && c <= 125 => Ok(c),
            _ => Err(crate::prefs::tr("`count` (1-125) requis pour ascii/hex", "`count` (1-125) required for ascii/hex").into()),
        }
    }
}

pub fn run_check(c: &mut Client, ch: &Check) -> CheckResult {
    let fail = |raw: Vec<u16>, value: Option<String>, detail: String| CheckResult { name: ch.name.clone(), address: ch.address, raw, value, ok: false, detail };
    let n = match ch.register_count() {
        Ok(n) => n,
        Err(e) => return fail(vec![], None, e),
    };
    let read = if ch.is_bit_zone() {
        let fc = if ch.zone == "coil" { FC_READ_COILS } else { FC_READ_DISCRETE };
        c.read_bits(fc, ch.address, 1).map(|b| vec![b[0] as u16])
    } else {
        let fc = if ch.zone.starts_with("in") { FC_READ_INPUT } else { FC_READ_HOLDING };
        c.read_regs(fc, ch.address, n)
    };
    let raw = match read {
        Ok(r) => r,
        Err(e) => return fail(vec![], None, format!("{} {e}", crate::prefs::tr("lecture impossible :", "read failed:"))),
    };
    let fmt = if ch.is_bit_zone() { DataFormat::U16 } else { ch.format };
    let v = match decode(&raw, fmt, ch.order) {
        Ok(v) => v,
        Err(e) => return fail(raw, None, e),
    };
    let shown = match v.as_f64() {
        Some(x) => crate::decode::Value::Num(x * ch.scale + ch.offset).to_string(),
        None => v.to_string(),
    };
    CheckResult {
        name: ch.name.clone(),
        address: ch.address,
        raw,
        value: Some(shown),
        ok: true,
        detail: crate::prefs::tr("lisible", "readable").into(),
    }
}

pub fn run_plan(c: &mut Client, plan: &Plan) -> Vec<CheckResult> {
    plan.checks.iter().map(|ch| run_check(c, ch)).collect()
}
