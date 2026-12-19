//! Écriture d'une valeur dans un appareil : conversion (coef./décalage/format), trame, vérification.
//!
//! Seules les zones `holding` (FC06 / FC16) et `coil` (FC05) s'écrivent ; `input` et `discrete` sont en lecture seule.

use crate::prefs::tr;
use crate::decode::{decode, encode, DataFormat};
use crate::protocol::{Client, FC_WRITE_COIL, FC_WRITE_REG, FC_WRITE_REGS};
use crate::verify::{run_check, Check};

/// Ce qui sera envoyé, calculé à partir du texte saisi.
#[derive(Debug, Clone, PartialEq)]
pub struct WritePlan {
    pub fc: u8,
    /// Adresse sur le fil.
    pub address: u16,
    /// Registres à écrire (vide pour une bobine).
    pub regs: Vec<u16>,
    /// Valeur de la bobine (FC05).
    pub bit: bool,
    /// Valeur brute (avant coef. / décalage), pour affichage.
    pub raw: f64,
    pub notes: Vec<String>,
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

    /// Même écriture avec d'autres valeurs (pour remettre l'ancienne valeur).
    fn with_raw_regs(&self, raw: &[u16]) -> WritePlan {
        WritePlan { regs: raw.to_vec(), bit: raw.first().is_some_and(|v| *v != 0), ..self.clone() }
    }
}

/// Peut-on écrire dans cette ligne ?
pub fn writable(c: &Check) -> Result<(), String> {
    match c.zone.as_str() {
        "holding" | "coil" => Ok(()),
        _ => Err(tr("lecture seule : cette zone (Input / Discrete) ne peut pas être écrite", "read-only: this zone (Input / Discrete) cannot be written").into()),
    }
}

/// Convertit le texte saisi (valeur affichée, avec coef. et décalage) en trame d'écriture.
pub fn plan(c: &Check, text: &str) -> Result<WritePlan, String> {
    writable(c)?;
    let t = text.trim();
    if t.is_empty() {
        return Err(tr("Saisis la valeur à écrire.", "Enter the value to write.").into());
    }
    if c.zone == "coil" {
        let bit = match t.to_lowercase().as_str() {
            "1" | "on" | "true" | "vrai" => true,
            "0" | "off" | "false" | "faux" => false,
            _ => return Err(tr("Une bobine (coil) vaut 0 ou 1.", "A coil is 0 or 1.").into()),
        };
        return Ok(WritePlan { fc: FC_WRITE_COIL, address: c.address, regs: vec![], bit, raw: bit as u8 as f64, notes: vec![] });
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
            notes.push(format!("{} : {raw} → {r}.", tr("Valeur brute arrondie", "Raw value rounded")));
        }
        raw = r;
    }
    let regs = encode(raw, c.format, c.order)?;
    if matches!(c.format, DataFormat::U8Hi | DataFormat::U8Lo | DataFormat::I8Hi | DataFormat::I8Lo) {
        notes.push(tr("Attention : un registre fait 16 bits, l'autre octet sera écrit à 00.", "Warning: a register is 16 bits, the other byte will be written as 00.").into());
    }
    let fc = if regs.len() == 1 { FC_WRITE_REG } else { FC_WRITE_REGS };
    Ok(WritePlan { fc, address: c.address, regs, bit: false, raw, notes })
}

/// Valeur affichée que l'on obtiendra en relisant ce qui va être écrit.
pub fn shown_after(c: &Check, p: &WritePlan) -> String {
    if c.zone == "coil" {
        return (p.bit as u8).to_string();
    }
    match decode(&p.regs, c.format, c.order).ok().and_then(|v| v.as_f64()) {
        Some(x) => crate::decode::Value::Num(x * c.scale + c.offset).to_string(),
        None => "?".into(),
    }
}

/// Une étape du déroulé d'une écriture.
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

/// Écrit, puis (au choix) relit pour vérifier, ou fait un test réversible : écrit, vérifie, remet l'ancienne valeur.
pub fn execute(client: &mut Client, c: &Check, p: &WritePlan, verify: bool, reversible: bool) -> Vec<Step> {
    let mut steps = vec![];
    let mut step = |text: String, ok: bool| steps.push(Step { text, ok });
    let expected: Vec<u16> = if c.zone == "coil" { vec![p.bit as u16] } else { p.regs.clone() };
    let old = if reversible {
        match read_raw(client, c) {
            Ok(o) => {
                step(format!("{} : {}", tr("Ancienne valeur lue", "Old value read"), o.iter().map(|w| format!("{w:04X}")).collect::<Vec<_>>().join(" ")), true);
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
        Ok(()) => step(format!("{} ({}) : {}", tr("Écriture envoyée", "Write sent"), p.fc_name().split(' ').next().unwrap_or(""), tr("l'appareil a confirmé.", "the device confirmed.")), true),
        Err(e) => {
            step(format!("{} : {e}", tr("Écriture refusée", "Write rejected")), false);
            return steps;
        }
    }
    if verify || reversible {
        match read_raw(client, c) {
            Ok(r) if r == expected => step(tr("Relecture : identique à la valeur écrite.", "Read-back: identical to the value written.").into(), true),
            Ok(r) => step(format!("{} {} {} {} {}", tr("Relecture :", "Read-back:"), hexw(&r), tr("au lieu de", "instead of"), hexw(&expected), tr("(l'appareil a peut-être modifié ou refusé la valeur).", "(the device may have changed or rejected the value).")), false),
            Err(e) => step(format!("{} : {e}", tr("Relecture impossible", "Read-back failed")), false),
        }
    }
    if let Some(o) = old {
        match send(client, &p.with_raw_regs(&o)) {
            Ok(()) => match read_raw(client, c) {
                Ok(r) if r == o => step(tr("Ancienne valeur remise en place et vérifiée.", "Old value restored and verified.").into(), true),
                Ok(r) => step(format!("{} {} {} {} — {}", tr("Remise en place : relecture", "Restore: read-back"), hexw(&r), tr("au lieu de", "instead of"), hexw(&o), tr("vérifie l'appareil.", "check the device.")), false),
                Err(e) => step(format!("{} : {e}", tr("Remise en place envoyée, relecture impossible", "Restore sent, read-back failed")), false),
            },
            Err(e) => step(format!("{} : {e} — {}", tr("ÉCHEC de la remise en place de l'ancienne valeur", "FAILED to restore the old value"), tr("vérifie l'appareil.", "check the device.")), false),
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
        // 21.5 affiché, coef 0.1, décalage 0 → brut 215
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
        // arrondi signalé, hors plage refusé, zone en lecture seule refusée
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
    fn execute_and_restore() {
        let c = check(DataFormat::U16, ByteOrder::Abcd, 1.0, 0.0, "holding");
        let mut client = Client::new(Box::new(Mock(HashMap::from([(10, 7)]), vec![])), 1);
        let p = plan(&c, "42").unwrap();
        let steps = execute(&mut client, &c, &p, true, false);
        assert!(steps.iter().all(|s| s.ok), "{steps:?}");
        assert_eq!(client.read_regs(3, 10, 1).unwrap(), vec![42]);
        // test réversible : l'ancienne valeur (42) revient
        let p = plan(&c, "99").unwrap();
        let steps = execute(&mut client, &c, &p, false, true);
        assert!(steps.iter().all(|s| s.ok), "{steps:?}");
        assert_eq!(steps.len(), 4);
        assert_eq!(client.read_regs(3, 10, 1).unwrap(), vec![42]);
        // adresse inexistante : la lecture préalable échoue, rien n'est écrit
        let c2 = Check { address: 500, ..c.clone() };
        let steps = execute(&mut client, &c2, &plan(&c2, "1").unwrap(), true, true);
        assert!(!steps[0].ok && steps.len() == 1);
    }
}
