//! Writing a value to a device: conversion (scale/offset/format), frame, verification.
//!
//! Only `holding` (FC06 / FC16) and `coil` (FC05) are writable; `input` and `discrete` are read-only.

use crate::prefs::{colon, tr};
use crate::decode::{decode, encode, DataFormat};
use crate::protocol::{Client, FC_WRITE_COIL, FC_WRITE_REG, FC_WRITE_REGS};
use crate::verify::{run_check, Check};
use std::time::{Duration, Instant};

/// What will be sent, computed from the typed text.
#[derive(Debug, Clone, PartialEq)]
pub struct WritePlan {
    pub fc: u8,
    /// Wire address.
    pub address: u16,
    /// Registers to write (empty for a coil).
    pub regs: Vec<u16>,
    /// Coil value (FC05).
    pub bit: bool,
    /// Raw value (before scale/offset), for display.
    pub raw: f64,
    pub notes: Vec<String>,
    /// Single-bit write inside registers: `bit` is the wanted state of this bit.
    pub one_bit: Option<u8>,
}

impl WritePlan {
    pub fn pdu(&self) -> Vec<u8> {
        let a = self.address.to_be_bytes();
        match self.fc {
            FC_WRITE_COIL => vec![FC_WRITE_COIL, a[0], a[1], if self.bit { 0xFF } else { 0 }, 0],
            FC_WRITE_REG => vec![FC_WRITE_REG, a[0], a[1], (self.regs[0] >> 8) as u8, self.regs[0] as u8],
            _ => {
                let n = self.regs.len() as u16;
                let mut p = vec![FC_WRITE_REGS, a[0], a[1], (n >> 8) as u8, n as u8, (n * 2) as u8];
                p.extend(self.regs.iter().flat_map(|r| r.to_be_bytes()));
                p
            }
        }
    }

    pub fn fc_name(&self) -> &'static str {
        match self.fc {
            FC_WRITE_COIL => "FC05 · Write Single Coil",
            FC_WRITE_REG => "FC06 · Write Single Register",
            _ => "FC16 · Write Multiple Registers",
        }
    }

    /// Same write with other values (to put the old value back).
    fn with_raw_regs(&self, raw: &[u16]) -> WritePlan {
        WritePlan { regs: raw.to_vec(), bit: raw.first().is_some_and(|v| *v != 0), ..self.clone() }
    }
}

/// Can this row be written?
pub fn writable(c: &Check) -> Result<(), String> {
    match c.zone.as_str() {
        "holding" | "coil" => Ok(()),
        _ => Err(tr("lecture seule : cette zone (Input / Discrete) ne peut pas être écrite", "read-only: this zone (Input / Discrete) cannot be written").into()),
    }
}

/// Registers with one bit of the value set or cleared, the other bits untouched.
fn with_bit(c: &Check, current: &[u16], n: u8, on: bool) -> Option<Vec<u16>> {
    let (width, _) = crate::conv::int_layout(c.format)?;
    if width == 8 {
        let shift = if matches!(c.format, DataFormat::U8Hi | DataFormat::I8Hi) { n + 8 } else { n };
        let old = *current.first()?;
        return Some(vec![old & !(1 << shift) | ((on as u16) << shift)]);
    }
    let old = crate::conv::logical_from_regs(current, c.format, c.order)?;
    let new = old & !(1u64 << n) | ((on as u64) << n);
    // the byte order is its own inverse
    Some(crate::conv::regs_from_pattern(crate::conv::reorder(new, width, c.order), width))
}

fn parse_bit(text: &str) -> Option<bool> {
    match text.to_lowercase().as_str() {
        "1" | "on" | "true" | "vrai" => Some(true),
        "0" | "off" | "false" | "faux" => Some(false),
        _ => None,
    }
}

/// Like [`plan`], with the registers currently read: needed to change a single bit of a register.
pub fn plan_with(c: &Check, text: &str, current: &[u16]) -> Result<WritePlan, String> {
    let Some(n) = c.single_bit() else { return plan(c, text) };
    writable(c)?;
    let on = parse_bit(text.trim()).ok_or_else(|| tr("Un bit vaut 0 ou 1.", "A bit is 0 or 1.").to_string())?;
    let regs = with_bit(c, current, n, on).ok_or_else(|| tr("Lis d'abord la ligne : les autres bits doivent être conservés.", "Read the row first: the other bits must be kept.").to_string())?;
    let fc = if regs.len() == 1 { FC_WRITE_REG } else { FC_WRITE_REGS };
    let notes = vec![tr("Seul ce bit change : les autres sont relus juste avant l'envoi puis réécrits tels quels.", "Only this bit changes: the others are read again just before sending, then written back unchanged.").into()];
    Ok(WritePlan { fc, address: c.address, regs, bit: on, raw: on as u8 as f64, notes, one_bit: Some(n) })
}

/// Converts the typed text (displayed value, with scale and offset) into a write frame.
pub fn plan(c: &Check, text: &str) -> Result<WritePlan, String> {
    writable(c)?;
    if c.single_bit().is_some() {
        return Err(tr("Lis d'abord la ligne : les autres bits doivent être conservés.", "Read the row first: the other bits must be kept.").into());
    }
    let t = text.trim();
    if t.is_empty() {
        return Err(tr("Saisis la valeur à écrire.", "Enter the value to write.").into());
    }
    if c.zone == "coil" {
        let bit = parse_bit(t).ok_or_else(|| tr("Une bobine (coil) vaut 0 ou 1.", "A coil is 0 or 1.").to_string())?;
        return Ok(WritePlan { fc: FC_WRITE_COIL, address: c.address, regs: vec![], bit, raw: bit as u8 as f64, notes: vec![], one_bit: None });
    }
    let v: f64 = t.replace(',', ".").parse().map_err(|_| tr("Valeur non numérique.", "Value is not numeric.").to_string())?;
    if !v.is_finite() {
        return Err(tr("Valeur non finie.", "Value is not finite.").into());
    }
    if c.scale == 0.0 {
        return Err(tr("Coefficient nul : conversion impossible.", "Zero coefficient: conversion impossible.").into());
    }
    let mut raw = (v - c.offset) / c.scale;
    let mut notes = vec![];
    let is_float = matches!(c.format, DataFormat::F32 | DataFormat::F64);
    if !is_float {
        let r = raw.round();
        if (r - raw).abs() > 1e-9 {
            notes.push(format!("{} {raw} → {r}.", tr("Valeur brute arrondie :", "Raw value rounded:")));
        }
        raw = r;
    }
    let regs = encode(raw, c.format, c.order)?;
    if matches!(c.format, DataFormat::U8Hi | DataFormat::U8Lo | DataFormat::I8Hi | DataFormat::I8Lo) {
        notes.push(tr("Attention : un registre fait 16 bits, l'autre octet sera écrit à 00.", "Warning: a register is 16 bits, the other byte will be written as 00.").into());
    }
    let fc = if regs.len() == 1 { FC_WRITE_REG } else { FC_WRITE_REGS };
    Ok(WritePlan { fc, address: c.address, regs, bit: false, raw, notes, one_bit: None })
}

/// Displayed value expected when reading back what will be written.
pub fn shown_after(c: &Check, p: &WritePlan) -> String {
    if c.zone == "coil" || p.one_bit.is_some() {
        return (p.bit as u8).to_string();
    }
    match decode(&p.regs, c.format, c.order).ok().and_then(|v| v.as_f64()) {
        Some(x) => crate::conv::scaled_num(x, c.scale, c.offset),
        None => "?".into(),
    }
}

/// One step of a write sequence.
#[derive(Debug, Clone)]
pub struct Step {
    pub text: String,
    pub ok: bool,
}

fn send(client: &mut Client, p: &WritePlan) -> Result<(), String> {
    client.call(&p.pdu()).map(|_| ()).map_err(|e| e.to_string())
}

fn read_raw(client: &mut Client, c: &Check) -> Result<Vec<u16>, String> {
    let r = run_check(client, c);
    if r.ok { Ok(r.raw) } else { Err(r.detail) }
}

/// How long a device is given to apply a confirmed write before the read-back counts as different.
const SETTLE: Duration = Duration::from_millis(1000);

/// Reads until the value matches or [`SETTLE`] is over: many PLCs confirm a write at once and
/// apply it at their next cycle. Returns the last value and the milliseconds it took (0: at once).
fn read_back(client: &mut Client, c: &Check, expected: &[u16]) -> Result<(Vec<u16>, u128), String> {
    let start = Instant::now();
    let mut r = read_raw(client, c)?;
    let mut ms = 0;
    while r != expected && start.elapsed() < SETTLE {
        std::thread::sleep(Duration::from_millis(100));
        r = read_raw(client, c)?;
        ms = start.elapsed().as_millis();
    }
    Ok((r, ms))
}

/// Writes, then optionally reads back, or runs a reversible test: write, check, restore the old value.
pub fn execute(client: &mut Client, c: &Check, p: &WritePlan, verify: bool, reversible: bool) -> Vec<Step> {
    let mut steps = vec![];
    let mut step = |text: String, ok: bool| steps.push(Step { text, ok });
    if client.is_broadcast() {
        // nothing can be read back: no restore, no way to keep the other bits of a register
        if reversible || p.one_bit.is_some() {
            step(tr("Impossible en diffusion (adresse 0) : aucun esclave ne peut être relu. Rien n'a été écrit.", "Not possible as a broadcast (address 0): no slave can be read back. Nothing was written.").into(), false);
            return steps;
        }
        match send(client, p) {
            Ok(()) => step(tr("Écriture diffusée à tous les esclaves. Aucune réponse n'est prévue : vérifie sur les appareils.", "Write broadcast to every slave. No answer is expected: check on the devices.").into(), true),
            Err(e) => step(format!("{} {e}", tr("Envoi impossible :", "Sending failed:")), false),
        }
        return steps;
    }
    // one bit: the frame is rebuilt from a fresh read, so the other bits are not overwritten
    // with the values of an older read
    let fresh;
    let p = match p.one_bit {
        Some(n) => match read_raw(client, c).and_then(|now| with_bit(c, &now, n, p.bit).ok_or_else(|| tr("registres manquants", "missing registers").to_string())) {
            Ok(regs) => {
                fresh = WritePlan { regs, ..p.clone() };
                &fresh
            }
            Err(e) => {
                step(format!("{} ({e}). {}", tr("Lecture des autres bits impossible", "Cannot read the other bits"), tr("Rien n'a été écrit.", "Nothing was written.")), false);
                return steps;
            }
        },
        None => p,
    };
    let expected: Vec<u16> = if c.zone == "coil" { vec![p.bit as u16] } else { p.regs.clone() };
    let old = if reversible {
        match read_raw(client, c) {
            Ok(o) => {
                step(format!("{} {}", tr("Ancienne valeur lue :", "Old value read:"), o.iter().map(|w| format!("{w:04X}")).collect::<Vec<_>>().join(" ")), true);
                Some(o)
            }
            Err(e) => {
                step(format!("{} ({e}). {}", tr("Test réversible annulé : lecture de l'ancienne valeur impossible", "Reversible test cancelled: cannot read the old value"), tr("Rien n'a été écrit.", "Nothing was written.")), false);
                return steps;
            }
        }
    } else {
        None
    };
    match send(client, p) {
        Ok(()) => step(format!("{} ({}){} {}", tr("Écriture envoyée", "Write sent"), p.fc_name().split(' ').next().unwrap_or(""), colon(), tr("l'appareil a confirmé.", "the device confirmed.")), true),
        Err(e) => {
            step(format!("{} {e}", tr("Écriture refusée :", "Write rejected:")), false);
            return steps;
        }
    }
    if verify || reversible {
        match read_back(client, c, &expected) {
            Ok((r, 0)) if r == expected => step(tr("Relecture : identique à la valeur écrite.", "Read-back: identical to the value written.").into(), true),
            Ok((r, ms)) if r == expected => step(format!("{} {ms} ms.", tr("Relecture : identique à la valeur écrite, prise en compte après", "Read-back: identical to the value written, applied after")), true),
            Ok((r, _)) => step(format!("{} {} {} {} {}", tr("Relecture :", "Read-back:"), hexw(&r), tr("au lieu de", "instead of"), hexw(&expected), tr("(l'appareil a peut-être modifié ou refusé la valeur).", "(the device may have changed or rejected the value).")), false),
            Err(e) => step(format!("{} {e}", tr("Relecture impossible :", "Read-back failed:")), false),
        }
    }
    if let Some(o) = old {
        match send(client, &p.with_raw_regs(&o)) {
            Ok(()) => match read_raw(client, c) {
                Ok(r) if r == o => step(tr("Ancienne valeur remise en place et vérifiée.", "Old value restored and verified.").into(), true),
                Ok(r) => step(format!("{} {} {} {} — {}", tr("Remise en place : relecture", "Restore: read-back"), hexw(&r), tr("au lieu de", "instead of"), hexw(&o), tr("vérifie l'appareil.", "check the device.")), false),
                Err(e) => step(format!("{} {e}", tr("Remise en place envoyée, relecture impossible :", "Restore sent, read-back failed:")), false),
            },
            Err(e) => step(format!("{} {e} — {}", tr("ÉCHEC de la remise en place de l'ancienne valeur :", "FAILED to restore the old value:"), tr("vérifie l'appareil.", "check the device.")), false),
        }
    }
    steps
}

fn hexw(w: &[u16]) -> String {
    w.iter().map(|x| format!("{x:04X}")).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decode::ByteOrder;
    use crate::protocol::{Error, Result, Transport};
    use std::collections::HashMap;

    /// Coil device that applies a write only after `1` more reads, like a PLC at its next cycle.
    struct Late(bool, bool, u32);
    impl Transport for Late {
        fn request(&mut self, _unit: u8, pdu: &[u8]) -> Result<Vec<u8>> {
            match pdu[0] {
                1 => {
                    if self.2 == 0 {
                        self.0 = self.1;
                    }
                    self.2 = self.2.saturating_sub(1);
                    Ok(vec![1, 1, self.0 as u8])
                }
                5 => {
                    self.1 = pdu[3] == 0xFF;
                    Ok(pdu.to_vec())
                }
                _ => Err(Error::Exception(1)),
            }
        }
    }

    #[test]
    fn read_back_waits_for_a_late_device() {
        let c = check(DataFormat::U16, ByteOrder::Abcd, 1.0, 0.0, "coil");
        let p = plan(&c, "1").unwrap();
        let mut client = Client::new(Box::new(Late(false, false, 3)), 1);
        let steps = execute(&mut client, &c, &p, true, false);
        assert!(steps.iter().all(|s| s.ok), "{steps:?}");
        // never applied: still reported as different
        let mut client = Client::new(Box::new(Late(false, false, u32::MAX)), 1);
        let steps = execute(&mut client, &c, &p, true, false);
        assert!(!steps.last().unwrap().ok, "{steps:?}");
    }

    struct Mock(HashMap<u16, u16>, Vec<Vec<u8>>);
    impl Transport for Mock {
        fn request(&mut self, _unit: u8, pdu: &[u8]) -> Result<Vec<u8>> {
            self.1.push(pdu.to_vec());
            let w = |i: usize| u16::from_be_bytes([pdu[i], pdu[i + 1]]);
            match pdu[0] {
                3 => {
                    let mut out = vec![3, (w(3) * 2) as u8];
                    for i in 0..w(3) {
                        out.extend(self.0.get(&(w(1) + i)).ok_or(Error::Exception(2))?.to_be_bytes());
                    }
                    Ok(out)
                }
                6 => {
                    self.0.insert(w(1), w(3));
                    Ok(pdu.to_vec())
                }
                16 => {
                    for i in 0..w(3) {
                        self.0.insert(w(1) + i, w(6 + 2 * i as usize));
                    }
                    Ok(pdu[..5].to_vec())
                }
                _ => Err(Error::Exception(1)),
            }
        }
    }

    fn check(fmt: DataFormat, order: ByteOrder, scale: f64, offset: f64, zone: &str) -> Check {
        let mut c: Check = serde_json::from_str(r#"{"name":"x","address":10,"format":"u16"}"#).unwrap();
        c.format = fmt;
        c.order = order;
        c.scale = scale;
        c.offset = offset;
        c.zone = zone.into();
        c
    }

    #[test]
    fn encode_roundtrip_all_orders() {
        for order in ByteOrder::ALL {
            for (fmt, v) in [(DataFormat::U16, 513.0), (DataFormat::I16, -7.0), (DataFormat::U32, 70000.0), (DataFormat::I32, -123456.0), (DataFormat::F32, 12.5), (DataFormat::F64, -0.25), (DataFormat::U64, 5_000_000_000.0), (DataFormat::I64, -5_000_000_000.0)] {
                let regs = encode(v, fmt, order).unwrap();
                assert_eq!(decode(&regs, fmt, order).unwrap().as_f64().unwrap(), v, "{fmt:?} {order:?}");
            }
        }
        assert!(encode(70000.0, DataFormat::U16, ByteOrder::Abcd).is_err());
        assert!(encode(1.5, DataFormat::U16, ByteOrder::Abcd).is_err());
        assert_eq!(encode(0x12 as f64, DataFormat::U8Hi, ByteOrder::Abcd).unwrap(), vec![0x1200]);
        assert_eq!(encode(-1.0, DataFormat::I8Lo, ByteOrder::Abcd).unwrap(), vec![0x00FF]);
    }

    #[test]
    fn plans() {
        // 21.5 displayed, scale 0.1, offset 0 → raw 215
        let c = check(DataFormat::U16, ByteOrder::Abcd, 0.1, 0.0, "holding");
        let p = plan(&c, "21,5").unwrap();
        assert_eq!(p.regs, vec![215]);
        assert_eq!(p.pdu(), vec![6, 0, 10, 0, 215]);
        assert_eq!(shown_after(&c, &p), "21.5");
        // 32 bits → FC16
        let c = check(DataFormat::F32, ByteOrder::Cdab, 1.0, 0.0, "holding");
        let p = plan(&c, "50").unwrap();
        assert_eq!(p.fc, FC_WRITE_REGS);
        assert_eq!(p.pdu(), vec![16, 0, 10, 0, 2, 4, 0, 0, 0x42, 0x48]);
        // rounding reported, out of range rejected, read-only zone rejected
        let c = check(DataFormat::U16, ByteOrder::Abcd, 1.0, 0.0, "holding");
        assert!(!plan(&c, "3.4").unwrap().notes.is_empty());
        assert!(plan(&c, "-1").unwrap_err().contains("hors plage"));
        assert!(plan(&c, "abc").is_err());
        let ro = check(DataFormat::U16, ByteOrder::Abcd, 1.0, 0.0, "input");
        assert!(plan(&ro, "1").is_err());
        let coil = check(DataFormat::U16, ByteOrder::Abcd, 1.0, 0.0, "coil");
        assert_eq!(plan(&coil, "on").unwrap().pdu(), vec![5, 0, 10, 0xFF, 0]);
        assert!(plan(&coil, "2").is_err());
    }

    #[test]
    fn one_bit_write_keeps_the_other_bits() {
        for (fmt, order) in [(DataFormat::U16, ByteOrder::Abcd), (DataFormat::U16, ByteOrder::Badc), (DataFormat::U32, ByteOrder::Cdab), (DataFormat::U8Hi, ByteOrder::Abcd)] {
            let mut c = check(fmt, order, 1.0, 0.0, "holding");
            c.bits = true;
            c.bit = Some(2);
            assert!(plan(&c, "1").is_err(), "needs the current registers");
            // the device changed since the row was read: the fresh value wins
            let mut client = Client::new(Box::new(Mock(HashMap::from([(10, 0x8001), (11, 0x0100)]), vec![])), 1);
            let p = plan_with(&c, "1", &[0, 0]).unwrap();
            let before = read_raw(&mut client, &c).unwrap();
            assert!(execute(&mut client, &c, &p, true, false).iter().all(|s| s.ok));
            let after = read_raw(&mut client, &c).unwrap();
            let l = |r: &[u16]| crate::conv::logical_from_regs(r, fmt, order).unwrap();
            assert_eq!(l(&after), l(&before) | 4, "{fmt:?} {order:?}");
            let others: u32 = before.iter().zip(&after).map(|(a, b)| (a ^ b).count_ones()).sum();
            assert_eq!(others, 1, "{fmt:?} {order:?}");
        }
    }

    struct Broadcast(Vec<Vec<u8>>);
    impl Transport for Broadcast {
        fn request(&mut self, _unit: u8, pdu: &[u8]) -> Result<Vec<u8>> {
            assert_eq!(pdu[0], 6, "nothing but the write is sent");
            self.0.push(pdu.to_vec());
            Ok(pdu.to_vec())
        }
        fn broadcasts(&self, unit: u8) -> bool {
            unit == 0
        }
    }

    #[test]
    fn broadcast_write_is_not_read_back() {
        let c = check(DataFormat::U16, ByteOrder::Abcd, 1.0, 0.0, "holding");
        let mut client = Client::new(Box::new(Broadcast(vec![])), 0);
        let p = plan(&c, "42").unwrap();
        let steps = execute(&mut client, &c, &p, true, false);
        assert!(steps.len() == 1 && steps[0].ok, "{steps:?}");
        // a reversible test or a single bit need a read: nothing is sent
        assert!(!execute(&mut client, &c, &p, true, true)[0].ok);
        let one = Check { bits: true, bit: Some(1), ..c.clone() };
        let p = plan_with(&one, "1", &[0]).unwrap();
        assert!(!execute(&mut client, &one, &p, true, false)[0].ok);
    }

    #[test]
    fn execute_and_restore() {
        let c = check(DataFormat::U16, ByteOrder::Abcd, 1.0, 0.0, "holding");
        let mut client = Client::new(Box::new(Mock(HashMap::from([(10, 7)]), vec![])), 1);
        let p = plan(&c, "42").unwrap();
        let steps = execute(&mut client, &c, &p, true, false);
        assert!(steps.iter().all(|s| s.ok), "{steps:?}");
        assert_eq!(client.read_regs(3, 10, 1).unwrap(), vec![42]);
        // reversible test: the old value (42) comes back
        let p = plan(&c, "99").unwrap();
        let steps = execute(&mut client, &c, &p, false, true);
        assert!(steps.iter().all(|s| s.ok), "{steps:?}");
        assert_eq!(steps.len(), 4);
        assert_eq!(client.read_regs(3, 10, 1).unwrap(), vec![42]);
        // unknown address: the initial read fails, nothing is written
        let c2 = Check { address: 500, ..c.clone() };
        let steps = execute(&mut client, &c2, &plan(&c2, "1").unwrap(), true, true);
        assert!(!steps[0].ok && steps.len() == 1);
    }
}
