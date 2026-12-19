//! Exploration de la table Modbus d'un appareil (lecture seule par défaut).

use crate::protocol::*;
use serde::Serialize;
use std::collections::{BTreeMap, VecDeque};
use std::thread::sleep;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zone {
    Coils,
    DiscreteInputs,
    InputRegisters,
    HoldingRegisters,
}

impl Zone {
    pub const ALL: [Zone; 4] = [Zone::Coils, Zone::DiscreteInputs, Zone::InputRegisters, Zone::HoldingRegisters];

    pub fn name(self) -> &'static str {
        match self {
            Zone::Coils => "coils",
            Zone::DiscreteInputs => "discrete_inputs",
            Zone::InputRegisters => "input_registers",
            Zone::HoldingRegisters => "holding_registers",
        }
    }
    pub fn fc(self) -> u8 {
        match self {
            Zone::Coils => FC_READ_COILS,
            Zone::DiscreteInputs => FC_READ_DISCRETE,
            Zone::InputRegisters => FC_READ_INPUT,
            Zone::HoldingRegisters => FC_READ_HOLDING,
        }
    }
    fn is_bits(self) -> bool {
        matches!(self, Zone::Coils | Zone::DiscreteInputs)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Range {
    pub start: u16,
    pub end: u16, // inclus
    pub values: Vec<u16>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ZoneReport {
    pub zone: &'static str,
    pub function_code: u8,
    pub status: String,
    pub requests: u32,
    pub ranges: Vec<Range>,
}

#[derive(Debug, Clone, Serialize)]
pub struct WriteTest {
    pub kind: &'static str,
    pub address: u16,
    pub original: u16,
    pub tested: u16,
    pub ok: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub target: String,
    pub unit: u8,
    pub device_id: Option<Vec<IdObject>>,
    pub device_id_error: Option<String>,
    pub zones: Vec<ZoneReport>,
    pub write_tests: Vec<WriteTest>,
}

pub struct ProbeOptions {
    pub max_address: u32, // exclusif, <= 65536
    pub delay: Duration,
    pub zones: Vec<Zone>,
    pub allow_write: bool,
    /// Taille minimale d'un bloc refusé avant d'être déclaré invalide (1 = exact, plus = plus rapide mais approximatif).
    pub granularity: u32,
}

fn merge(map: &BTreeMap<u16, u16>) -> Vec<Range> {
    let mut out: Vec<Range> = Vec::new();
    for (&a, &v) in map {
        match out.last_mut() {
            Some(r) if r.end != u16::MAX && r.end + 1 == a => {
                r.end = a;
                r.values.push(v);
            }
            _ => out.push(Range { start: a, end: a, values: vec![v] }),
        }
    }
    out
}

fn read_zone(c: &mut Client, zone: Zone, addr: u16, qty: u16) -> Result<Vec<u16>> {
    if zone.is_bits() {
        Ok(c.read_bits(zone.fc(), addr, qty)?.into_iter().map(u16::from).collect())
    } else {
        c.read_regs(zone.fc(), addr, qty)
    }
}

/// Cartographie une zone : lit par gros blocs, puis subdivise les blocs refusés (dichotomie).
pub fn discover_zone(c: &mut Client, zone: Zone, opt: &ProbeOptions, progress: &mut dyn FnMut(&str)) -> ZoneReport {
    let block: u32 = if zone.is_bits() { 512 } else { 100 };
    // Adresses affichées = adresses sur le fil + base ; la dernière adresse affichable est 65535.
    let base = c.address_base as u32;
    let max_address = opt.max_address.min(65536 - base);
    let mut found: BTreeMap<u16, u16> = BTreeMap::new();
    let mut queue: VecDeque<(u32, u32)> = VecDeque::new();
    let mut s = 0;
    while s < max_address {
        queue.push_back((s, block.min(max_address - s)));
        s += block;
    }
    let (mut requests, mut status, mut timeouts) = (0u32, "ok".to_string(), 0);
    while let Some((start, qty)) = queue.pop_front() {
        if !opt.delay.is_zero() {
            sleep(opt.delay);
        }
        requests += 1;
        if requests % 500 == 0 {
            progress(&format!("{} : {} requêtes, adresse {}", zone.name(), requests, start));
        }
        match read_zone(c, zone, (start + base) as u16, qty as u16) {
            Ok(vals) => {
                timeouts = 0;
                for (i, v) in vals.into_iter().enumerate() {
                    found.insert((start + base) as u16 + i as u16, v);
                }
            }
            Err(Error::Exception(0x01)) => {
                status = "non supportée (exception 0x01 fonction illégale)".into();
                break;
            }
            Err(Error::Exception(code)) => {
                if qty > opt.granularity.max(1) {
                    if opt.granularity <= 1 && qty <= 16 {
                        // petit bloc refusé : on teste chaque adresse directement
                        for a in (start..start + qty).rev() {
                            queue.push_front((a, 1));
                        }
                    } else {
                        let half = qty / 2;
                        queue.push_front((start + half, qty - half));
                        queue.push_front((start, half));
                    }
                } else if qty == 1 && code != 0x02 {
                    status = format!("ok (adresse {start} : exception 0x{code:02X} {})", exception_name(code));
                }
            }
            Err(Error::Timeout) => {
                timeouts += 1;
                if timeouts >= 3 {
                    status = "interrompue : l'appareil ne répond plus (3 délais consécutifs)".into();
                    break;
                }
                queue.push_front((start, qty)); // nouvel essai
            }
            Err(e) => {
                status = format!("interrompue : {e}");
                break;
            }
        }
    }
    ZoneReport { zone: zone.name(), function_code: zone.fc(), status, requests, ranges: merge(&found) }
}

/// Test d'écriture réversible : écrit une valeur différente, relit, puis restaure l'original.
fn write_tests(c: &mut Client, zones: &[ZoneReport]) -> Vec<WriteTest> {
    let mut out = Vec::new();
    let first = |name: &str| zones.iter().find(|z| z.zone == name).and_then(|z| z.ranges.first()).map(|r| (r.start, r.values[0]));

    if let Some((addr, orig)) = first("holding_registers") {
        let tested = orig ^ 1;
        let r = (|| -> Result<String> {
            c.write_single_reg(addr, tested)?;
            let back = c.read_regs(FC_READ_HOLDING, addr, 1)?[0];
            c.write_single_reg(addr, orig)?;
            let restored = c.read_regs(FC_READ_HOLDING, addr, 1)?[0];
            Ok(format!("relu={back}, restauré={restored}{}", if restored == orig { "" } else { " ⚠ NON RESTAURÉ" }))
        })();
        out.push(match r {
            Ok(d) => WriteTest { kind: "holding_register", address: addr, original: orig, tested, ok: !d.contains('⚠'), detail: d },
            Err(e) => {
                let _ = c.write_single_reg(addr, orig); // tentative de restauration
                WriteTest { kind: "holding_register", address: addr, original: orig, tested, ok: false, detail: e.to_string() }
            }
        });
    }
    if let Some((addr, orig)) = first("coils") {
        let tested = orig ^ 1;
        let r = (|| -> Result<String> {
            c.write_single_coil(addr, tested == 1)?;
            let back = c.read_bits(FC_READ_COILS, addr, 1)?[0];
            c.write_single_coil(addr, orig == 1)?;
            let restored = c.read_bits(FC_READ_COILS, addr, 1)?[0];
            Ok(format!("relu={back}, restauré={restored}{}", if restored == (orig == 1) { "" } else { " ⚠ NON RESTAURÉ" }))
        })();
        out.push(match r {
            Ok(d) => WriteTest { kind: "coil", address: addr, original: orig, tested, ok: !d.contains('⚠'), detail: d },
            Err(e) => {
                let _ = c.write_single_coil(addr, orig == 1);
                WriteTest { kind: "coil", address: addr, original: orig, tested, ok: false, detail: e.to_string() }
            }
        });
    }
    out
}

pub fn probe(c: &mut Client, target: &str, opt: &ProbeOptions, progress: &mut dyn FnMut(&str)) -> Report {
    let (device_id, device_id_error) = match c.read_device_id() {
        Ok(v) => (Some(v), None),
        Err(e) => (None, Some(e.to_string())),
    };
    let zones: Vec<ZoneReport> = opt.zones.iter().map(|&z| discover_zone(c, z, opt, progress)).collect();
    let write_tests = if opt.allow_write { write_tests(c, &zones) } else { Vec::new() };
    Report { target: target.to_string(), unit: c.unit, device_id, device_id_error, zones, write_tests }
}

impl Report {
    pub fn to_csv(&self) -> String {
        let mut s = String::from("zone,function_code,address,value\n");
        for z in &self.zones {
            for r in &z.ranges {
                for (i, v) in r.values.iter().enumerate() {
                    s.push_str(&format!("{},{},{},{}\n", z.zone, z.function_code, r.start as usize + i, v));
                }
            }
        }
        s
    }

    pub fn print_summary(&self) {
        println!("Cible : {} (unit {})", self.target, self.unit);
        match (&self.device_id, &self.device_id_error) {
            (Some(ids), _) => {
                println!("Identification :");
                for o in ids {
                    println!("  {:<20} {}", o.name, o.value);
                }
            }
            (_, Some(e)) => println!("Identification : non disponible ({e})"),
            _ => {}
        }
        for z in &self.zones {
            let total: usize = z.ranges.iter().map(|r| r.values.len()).sum();
            println!("\n{} (FC{:02}) — {} — {} adresses lisibles, {} requêtes", z.zone, z.function_code, z.status, total, z.requests);
            for r in &z.ranges {
                let preview: Vec<String> = r.values.iter().take(8).map(|v| v.to_string()).collect();
                let more = if r.values.len() > 8 { ", …" } else { "" };
                println!("  {:>5}..{:<5} ({} valeurs) [{}{}]", r.start, r.end, r.values.len(), preview.join(", "), more);
            }
        }
        for w in &self.write_tests {
            println!("\nTest d'écriture {} @{} : {} — {}", w.kind, w.address, if w.ok { "OK" } else { "ÉCHEC" }, w.detail);
        }
    }
}
