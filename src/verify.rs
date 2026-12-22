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
    /// With `bits`: the row follows this single bit of the value (0 = least significant).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bit: Option<u8>,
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

    /// The bit this row follows, if it is a single-bit row of an integer register.
    pub fn single_bit(&self) -> Option<u8> {
        let n = self.bit.filter(|_| self.bits && !self.is_bit_zone())?;
        let (width, _) = crate::conv::int_layout(self.format)?;
        ((n as u32) < width).then_some(n)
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
    if let Some(n) = ch.single_bit() {
        let Some(l) = crate::conv::logical_from_regs(&raw, ch.format, ch.order) else {
            return fail(raw, None, crate::prefs::tr("pas assez de registres", "not enough registers").into());
        };
        let value = Some(((l >> n) & 1).to_string());
        return CheckResult { name: ch.name.clone(), address: ch.address, raw, value, ok: true, detail: crate::prefs::tr("lisible", "readable").into() };
    }
    let fmt = if ch.is_bit_zone() { DataFormat::U16 } else { ch.format };
    let v = match decode(&raw, fmt, ch.order) {
        Ok(v) => v,
        Err(e) => return fail(raw, None, e),
    };
    let shown = match v.as_f64() {
        Some(x) => crate::conv::scaled_num(x, ch.scale, ch.offset),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{Error, Result, Transport};
    use std::sync::{Arc, Mutex};

    /// Device with holding (FC03) and input (FC04) registers, coils (FC01), discrete inputs (FC02).
    /// Records the function codes received.
    struct Dev {
        holding: Vec<u16>,
        input: Vec<u16>,
        coils: Vec<bool>,
        fcs: Arc<Mutex<Vec<u8>>>,
    }
    impl Transport for Dev {
        fn request(&mut self, _unit: u8, pdu: &[u8]) -> Result<Vec<u8>> {
            self.fcs.lock().unwrap().push(pdu[0]);
            let (addr, qty) = (u16::from_be_bytes([pdu[1], pdu[2]]) as usize, u16::from_be_bytes([pdu[3], pdu[4]]) as usize);
            match pdu[0] {
                1 | 2 => {
                    let b = self.coils.get(addr).ok_or(Error::Exception(2))?;
                    Ok(vec![pdu[0], 1, (*b as u8) ^ (pdu[0] == 2) as u8])
                }
                3 | 4 => {
                    let table = if pdu[0] == 3 { &self.holding } else { &self.input };
                    let regs = table.get(addr..addr + qty).ok_or(Error::Exception(2))?;
                    let mut out = vec![pdu[0], (qty * 2) as u8];
                    out.extend(regs.iter().flat_map(|r| r.to_be_bytes()));
                    Ok(out)
                }
                _ => Err(Error::Exception(1)),
            }
        }
    }

    fn client() -> (Client, Arc<Mutex<Vec<u8>>>) {
        let fcs = Arc::new(Mutex::new(vec![]));
        let dev = Dev {
            // 0: 215 · 1-2: 123.456f32 · 3-5: "Hi!\0" padded · 6-7: 70000 as u32
            holding: vec![215, 0x42F6, 0xE979, 0x4869, 0x2100, 0x0000, 0x0001, 0x1170],
            input: vec![0xFFFF],
            coils: vec![false, true],
            fcs: fcs.clone(),
        };
        (Client::new(Box::new(dev), 1), fcs)
    }

    fn check(json: &str) -> Check {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn json_defaults() {
        let c = check(r#"{"name":"t","address":3,"format":"u16"}"#);
        assert_eq!((c.zone.as_str(), c.order, c.scale, c.offset, c.count), ("holding", ByteOrder::Abcd, 1.0, 0.0, None));
        assert!(c.group.is_empty() && c.unit.is_empty() && !c.bits);
        // `bits` is only written when true (lighter project files)
        assert!(!serde_json::to_string(&c).unwrap().contains("bits"));
        let plan: Plan = serde_json::from_str(r#"{"checks":[{"name":"a","address":1,"format":"f32","order":"cdab","scale":0.1}]}"#).unwrap();
        assert_eq!(plan.checks[0].order, ByteOrder::Cdab);
        assert!(serde_json::from_str::<Check>(r#"{"name":"t","address":3,"format":"u17"}"#).is_err());
    }

    #[test]
    fn single_bit_row() {
        let (mut c, _) = client();
        // register 0 holds 215 = 0b1101_0111
        for (bit, expected) in [(0, "1"), (3, "0"), (7, "1")] {
            let r = run_check(&mut c, &check(&format!(r#"{{"name":"b","address":0,"format":"u16","bits":true,"bit":{bit}}}"#)));
            assert_eq!(r.value.as_deref(), Some(expected), "bit {bit}");
            assert_eq!(r.raw, vec![215]);
        }
        // a bit outside the value, or without the bits view, is ignored
        assert_eq!(check(r#"{"name":"b","address":0,"format":"u16","bits":true,"bit":16}"#).single_bit(), None);
        assert_eq!(check(r#"{"name":"b","address":0,"format":"u16","bit":3}"#).single_bit(), None);
    }

    #[test]
    fn register_count() {
        assert_eq!(check(r#"{"name":"t","address":0,"format":"u16"}"#).register_count(), Ok(1));
        assert_eq!(check(r#"{"name":"t","address":0,"format":"f64"}"#).register_count(), Ok(4));
        // the count is ignored when the format fixes it
        assert_eq!(check(r#"{"name":"t","address":0,"format":"u32","count":9}"#).register_count(), Ok(2));
        // bit zones always read one bit, whatever the format
        assert_eq!(check(r#"{"name":"t","zone":"coil","address":0,"format":"f64"}"#).register_count(), Ok(1));
        assert_eq!(check(r#"{"name":"t","address":0,"format":"ascii","count":125}"#).register_count(), Ok(125));
        for bad in [r#""format":"ascii""#, r#""format":"hex","count":0"#, r#""format":"hex","count":126"#] {
            assert!(check(&format!(r#"{{"name":"t","address":0,{bad}}}"#)).register_count().is_err(), "{bad}");
        }
    }

    #[test]
    fn reads_each_zone_with_its_function() {
        let (mut c, fcs) = client();
        let plan: Plan = serde_json::from_str(
            r#"{"checks":[
                {"name":"temp","address":0,"format":"u16","scale":0.1},
                {"name":"float","address":1,"format":"f32"},
                {"name":"text","address":3,"format":"ascii","count":3},
                {"name":"big","address":6,"format":"u32","offset":-70000},
                {"name":"in","zone":"input","address":0,"format":"i16"},
                {"name":"coil","zone":"coil","address":1,"format":"u16"},
                {"name":"di","zone":"discrete","address":1,"format":"u16"}
            ]}"#,
        )
        .unwrap();
        let r = run_plan(&mut c, &plan);
        assert!(r.iter().all(|x| x.ok), "{r:?}");
        let v: Vec<&str> = r.iter().map(|x| x.value.as_deref().unwrap()).collect();
        assert_eq!(v, vec!["21.5", "123.456", "Hi!", "0", "-1", "1", "0"]);
        assert_eq!(r[1].raw, vec![0x42F6, 0xE979]);
        assert_eq!(*fcs.lock().unwrap(), vec![3, 3, 3, 3, 4, 1, 2]);
    }

    #[test]
    fn failures_are_reported_not_panics() {
        let (mut c, fcs) = client();
        // address past the table: exception 02
        let r = run_check(&mut c, &check(r#"{"name":"far","address":7,"format":"u32"}"#));
        assert!(!r.ok && r.raw.is_empty() && r.value.is_none());
        assert!(r.detail.contains("0x02"), "{}", r.detail);
        // format without a count: nothing is sent
        let n = fcs.lock().unwrap().len();
        let r = run_check(&mut c, &check(r#"{"name":"txt","address":0,"format":"hex"}"#));
        assert!(!r.ok && r.detail.contains("count"));
        assert_eq!(fcs.lock().unwrap().len(), n);
    }
}
