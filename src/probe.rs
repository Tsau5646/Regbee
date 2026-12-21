//! Exploration of a device's Modbus table (read-only by default).

use crate::prefs::{colon, tr};
use crate::protocol::*;
use serde::Serialize;
use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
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
    /// Zone from its report name ("holding_registers"…).
    pub fn from_name(name: &str) -> Option<Zone> {
        Zone::ALL.into_iter().find(|z| z.name() == name)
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
    pub end: u16, // inclusive
    pub values: Vec<u16>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ZoneReport {
    pub zone: &'static str,
    pub function_code: u8,
    pub status: String,
    /// `false` if the exploration of the zone stopped before the end (partial result).
    pub complete: bool,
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
    /// First address to explore (displayed address, like `max_address`).
    pub start_address: u32,
    pub max_address: u32, // exclusive, <= 65536
    pub delay: Duration,
    pub zones: Vec<Zone>,
    pub allow_write: bool,
    /// Minimum size of a refused block before it is declared invalid (1 = exact, more = faster but approximate).
    pub granularity: u32,
    /// Control from another thread (stop, pause) and progress; `None` from the command line.
    pub control: Option<Arc<ProbeControl>>,
}

/// Control and progress of an exploration, shared with the window (read every frame).
#[derive(Default)]
pub struct ProbeControl {
    /// Stop as soon as possible: the partial result is returned.
    pub cancel: AtomicBool,
    /// Hold between two requests (no frame is sent during the pause).
    pub pause: AtomicBool,
    /// Addresses already handled, all zones together…
    pub done: AtomicU32,
    /// … out of this total.
    pub total: AtomicU32,
    /// Readable addresses found so far.
    pub found: AtomicU32,
}

impl ProbeControl {
    /// Progress between 0 and 1.
    pub fn fraction(&self) -> f32 {
        let total = self.total.load(Ordering::Relaxed);
        if total == 0 { 0.0 } else { (self.done.load(Ordering::Relaxed) as f32 / total as f32).min(1.0) }
    }
}

impl Default for ProbeOptions {
    fn default() -> Self {
        Self { start_address: 0, max_address: 1000, delay: Duration::ZERO, zones: Zone::ALL.to_vec(), allow_write: false, granularity: 1, control: None }
    }
}

impl ProbeOptions {
    fn cancelled(&self) -> bool {
        self.control.as_ref().is_some_and(|c| c.cancel.load(Ordering::Relaxed))
    }

    /// Waits while a pause is requested (returns at once if a stop is requested).
    fn wait_while_paused(&self) {
        if let Some(c) = &self.control {
            while c.pause.load(Ordering::Relaxed) && !c.cancel.load(Ordering::Relaxed) {
                sleep(Duration::from_millis(50));
            }
        }
    }

    fn add_done(&self, n: u32) {
        if let Some(c) = &self.control {
            c.done.fetch_add(n, Ordering::Relaxed);
        }
    }

    fn add_found(&self, n: u32) {
        if let Some(c) = &self.control {
            c.found.fetch_add(n, Ordering::Relaxed);
        }
    }

    /// Number of addresses explored per zone (for the progress bar).
    fn zone_span(&self, base: u32) -> u32 {
        let max = self.max_address.min(65536 - base);
        max - self.start_address.min(max)
    }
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

/// Consecutive "no usable answer" failures (timeout, unreadable frame, cut, gateway)
/// before checking that the device is still there.
const RETRIES_PER_BLOCK: u8 = 1;
/// Retries when the device answers "busy" (0x05 / 0x06).
const BUSY_RETRIES: u8 = 5;
/// Silent blocks (the device answers elsewhere but not there) tolerated before giving up the zone:
/// some devices ignore invalid addresses instead of answering with an exception, and
/// each silence costs a full timeout.
const MAX_SILENT_BLOCKS: u32 = 64;
/// Silent blocks tolerated while nothing has answered in the zone (device possibly absent).
const MAX_SILENT_BEFORE_ANSWER: u32 = 4;

/// Failure that proves nothing about the address read: the device did not answer, or badly.
fn is_link_failure(e: &Error) -> bool {
    match e {
        Error::Timeout | Error::Io(_) | Error::Protocol(_) => true,
        Error::Exception(code) => matches!(code, 0x0A | 0x0B),
    }
}

/// Does the device still answer? Any Modbus answer (value, or an exception other than a gateway
/// one) proves it. An address that already answered is re-read when possible.
fn alive(c: &mut Client, zone: Zone, known_good: Option<u16>, fallback: u16) -> bool {
    match read_zone(c, zone, known_good.unwrap_or(fallback), 1) {
        Ok(_) => true,
        Err(e) => !is_link_failure(&e),
    }
}

/// Maps a zone: reads in large blocks, then splits refused blocks (bisection).
///
/// Robustness:
/// - a timeout, an unreadable frame or a cut is retried, then we check that the device still answers
///   elsewhere: if so, the silent block is split (device ignoring invalid addresses),
///   otherwise the zone is interrupted and the status says so;
/// - "busy" (0x05 / 0x06) is retried after an increasing pause;
/// - "illegal function" (0x01) only marks the zone unsupported if nothing has answered there yet:
///   some devices use it for an unwired range.
pub fn discover_zone(c: &mut Client, zone: Zone, opt: &ProbeOptions, progress: &mut dyn FnMut(&str)) -> ZoneReport {
    let block: u32 = if zone.is_bits() { 512 } else { 100 };
    // Displayed addresses = wire addresses + base; the last displayable address is 65535.
    let base = c.address_base as u32;
    let max_address = opt.max_address.min(65536 - base);
    let first = opt.start_address.min(max_address);
    let mut found: BTreeMap<u16, u16> = BTreeMap::new();
    // (start, quantity, tries already made)
    let mut queue: VecDeque<(u32, u32, u8)> = VecDeque::new();
    let mut s = first;
    while s < max_address {
        queue.push_back((s, block.min(max_address - s), 0));
        s += block;
    }
    // address seen by the user (the client removes the base before sending)
    let shown = |a: u32| (a + base) as u16;
    let (mut requests, mut status, mut complete) = (0u32, "ok".to_string(), true);
    let mut answered = false; // has the device already answered anything in this zone?
    let mut known_good: Option<u16> = None;
    let mut silent_blocks = 0u32;
    let mut notes: Vec<String> = Vec::new();
    let granularity = opt.granularity.max(1);
    // Splits a refused block, or gives up the address if it is already small enough.
    let split = |queue: &mut VecDeque<(u32, u32, u8)>, start: u32, qty: u32| -> bool {
        if qty <= granularity {
            return false;
        }
        if granularity <= 1 && qty <= 16 {
            // small refused block: test each address directly
            for a in (start..start + qty).rev() {
                queue.push_front((a, 1, 0));
            }
        } else {
            let half = qty / 2;
            queue.push_front((start + half, qty - half, 0));
            queue.push_front((start, half, 0));
        }
        true
    };
    progress(&format!("{}{} {} {first}…{}", zone.name(), colon(), crate::prefs::tr("adresses", "addresses"), max_address.saturating_sub(1)));
    let span = max_address - first;
    let mut done_here = 0u32;
    let mark_done = |n: u32, done_here: &mut u32| {
        *done_here += n;
        opt.add_done(n);
    };
    while let Some((start, qty, tries)) = queue.pop_front() {
        opt.wait_while_paused();
        if opt.cancelled() {
            status = crate::prefs::tr("arrêtée à la demande (résultat partiel)", "stopped on request (partial result)").into();
            complete = false;
            break;
        }
        if !opt.delay.is_zero() {
            sleep(opt.delay);
        }
        requests += 1;
        if requests % 25 == 0 {
            progress(&format!(
                "{}{} {} {} / {}, {} {}, {} {}",
                zone.name(),
                colon(),
                crate::prefs::tr("adresse", "address"),
                start,
                max_address.saturating_sub(1),
                found.len(),
                crate::prefs::tr("lisible(s)", "readable"),
                requests,
                crate::prefs::tr("requêtes", "requests")
            ));
        }
        match read_zone(c, zone, shown(start), qty as u16) {
            Ok(vals) => {
                answered = true;
                known_good.get_or_insert(shown(start));
                mark_done(qty, &mut done_here);
                opt.add_found(vals.len() as u32);
                for (i, v) in vals.into_iter().enumerate() {
                    found.insert(shown(start) + i as u16, v);
                }
            }
            Err(Error::Exception(0x01)) if !answered => {
                status = crate::prefs::tr("non supportée (exception 0x01 fonction illégale)", "not supported (exception 0x01 illegal function)").into();
                break;
            }
            Err(Error::Exception(code @ (0x05 | 0x06))) if tries < BUSY_RETRIES => {
                answered = true;
                // increasing pause: 50, 100, 200, 400, 800 ms
                sleep(Duration::from_millis(50u64 << tries));
                queue.push_front((start, qty, tries + 1));
                if tries == 0 && code == 0x06 && notes.is_empty() {
                    notes.push(crate::prefs::tr("l'appareil a signalé être occupé (0x06), lectures retentées", "the device reported busy (0x06), reads retried").into());
                }
            }
            Err(e) if is_link_failure(&e) => {
                if tries < RETRIES_PER_BLOCK {
                    // short pause: lets a late answer or a line disturbance pass
                    sleep(Duration::from_millis(100));
                    queue.push_front((start, qty, tries + 1));
                    continue;
                }
                // Nothing has answered in the zone yet: "device silent on these addresses" cannot yet be told
                // from "device absent", so split a few times before concluding.
                let dead = if answered {
                    requests += 1;
                    !alive(c, zone, known_good, shown(start))
                } else {
                    silent_blocks >= MAX_SILENT_BEFORE_ANSWER
                };
                if dead {
                    status = format!(
                        "{} {start}{} {e})",
                        if answered {
                            crate::prefs::tr("interrompue : l'appareil ne répond plus (adresse", "interrupted: the device no longer answers (address")
                        } else {
                            crate::prefs::tr("interrompue : aucune réponse de l'appareil (adresse", "interrupted: no answer from the device (address")
                        },
                        colon()
                    );
                    complete = false;
                    break;
                }
                // The device answers elsewhere: this block is silent (addresses ignored by the device, or
                // block too large for it). Treat it as a refused block.
                silent_blocks += 1;
                if silent_blocks > MAX_SILENT_BLOCKS {
                    status = crate::prefs::tr(
                        "interrompue : l'appareil ne répond pas aux adresses invalides (pas d'exception), exploration trop lente ; réduis la plage",
                        "interrupted: the device does not answer invalid addresses (no exception), exploration too slow; narrow the range",
                    )
                    .into();
                    complete = false;
                    break;
                }
                if !split(&mut queue, start, qty) {
                    mark_done(qty, &mut done_here);
                }
            }
            Err(Error::Exception(code)) => {
                answered = true;
                let leaf = !split(&mut queue, start, qty);
                if leaf {
                    mark_done(qty, &mut done_here);
                }
                if leaf && qty == 1 && !matches!(code, 0x01 | 0x02) && notes.len() < 3 {
                    notes.push(format!("{} {start}{} exception 0x{code:02X} {}", crate::prefs::tr("adresse", "address"), colon(), exception_name(code)));
                }
            }
            Err(e) => {
                // unreachable: every error is covered above
                status = format!("{} {e}", crate::prefs::tr("interrompue :", "interrupted:"));
                complete = false;
                break;
            }
        }
    }
    // zone given up or unsupported: the rest counts as done for the progress bar
    opt.add_done(span.saturating_sub(done_here));
    if silent_blocks > 0 && complete {
        notes.push(format!("{silent_blocks} {}", crate::prefs::tr("bloc(s) sans réponse ignoré(s)", "silent block(s) skipped")));
    }
    if !notes.is_empty() {
        status = format!("{status} ({})", notes.join(" ; "));
    }
    ZoneReport { zone: zone.name(), function_code: zone.fc(), status, complete, requests, ranges: merge(&found) }
}

/// Re-reads ranges already found (one pass), in blocks of 100 registers or 512 bits, to compare
/// several reads. A failed block is retried once then skipped: its addresses are simply missing
/// from this read. Returns the values read and the number of skipped blocks.
/// `delay`: pause before each request, as during the scan.
/// `progress` receives the number of addresses handled after each block.
pub fn reread(c: &mut Client, zone: Zone, ranges: &[(u16, u16)], delay: Duration, control: Option<&ProbeControl>, progress: &mut dyn FnMut(u32)) -> (BTreeMap<u16, u16>, u32) {
    let block: u32 = if zone.is_bits() { 512 } else { 100 };
    let mut out = BTreeMap::new();
    let mut failed = 0;
    for &(start, end) in ranges {
        let mut a = start as u32;
        while a <= end as u32 {
            if let Some(ctl) = control {
                while ctl.pause.load(Ordering::Relaxed) && !ctl.cancel.load(Ordering::Relaxed) {
                    sleep(Duration::from_millis(50));
                }
                if ctl.cancel.load(Ordering::Relaxed) {
                    return (out, failed);
                }
            }
            if !delay.is_zero() {
                sleep(delay);
            }
            let qty = block.min(end as u32 - a + 1);
            let r = read_zone(c, zone, a as u16, qty as u16).or_else(|_| {
                sleep(Duration::from_millis(100));
                read_zone(c, zone, a as u16, qty as u16)
            });
            match r {
                Ok(vals) => {
                    for (i, v) in vals.into_iter().enumerate() {
                        out.insert(a as u16 + i as u16, v);
                    }
                }
                Err(_) => failed += 1,
            }
            progress(qty);
            a += qty;
        }
    }
    (out, failed)
}

/// Reversible write test: writes a different value, reads back, then restores the original.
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
            Ok(format!("{}={back}, {}={restored}{}{}", tr("relu", "read"), tr("restauré", "restored"), if back == tested { "" } else { tr(" ⚠ VALEUR NON ÉCRITE", " ⚠ VALUE NOT WRITTEN") }, if restored == orig { "" } else { tr(" ⚠ NON RESTAURÉ", " ⚠ NOT RESTORED") }))
        })();
        out.push(match r {
            Ok(d) => WriteTest { kind: "holding_register", address: addr, original: orig, tested, ok: !d.contains('⚠'), detail: d },
            Err(e) => {
                let _ = c.write_single_reg(addr, orig); // restore attempt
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
            Ok(format!("{}={back}, {}={restored}{}{}", tr("relu", "read"), tr("restauré", "restored"), if back == (tested == 1) { "" } else { tr(" ⚠ VALEUR NON ÉCRITE", " ⚠ VALUE NOT WRITTEN") }, if restored == (orig == 1) { "" } else { tr(" ⚠ NON RESTAURÉ", " ⚠ NOT RESTORED") }))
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
    if let Some(ctl) = &opt.control {
        ctl.total.store(opt.zone_span(c.address_base as u32) * opt.zones.len() as u32, Ordering::Relaxed);
    }
    let mut zones: Vec<ZoneReport> = Vec::new();
    for &z in &opt.zones {
        if opt.cancelled() {
            break;
        }
        zones.push(discover_zone(c, z, opt, progress));
    }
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
        println!("{} {} (unit {})", tr("Cible :", "Target:"), self.target, self.unit);
        match (&self.device_id, &self.device_id_error) {
            (Some(ids), _) => {
                println!("{}", tr("Identification :", "Identification:"));
                for o in ids {
                    println!("  {:<20} {}", o.name, o.value);
                }
            }
            (_, Some(e)) => println!("{} ({e})", tr("Identification : non disponible", "Identification: not available")),
            _ => {}
        }
        for z in &self.zones {
            let total: usize = z.ranges.iter().map(|r| r.values.len()).sum();
            let nonzero: usize = z.ranges.iter().map(|r| r.values.iter().filter(|&&v| v != 0).count()).sum();
            println!("\n{} (FC{:02}) — {} — {total} {} ({nonzero} {}), {} {}", z.zone, z.function_code, z.status, tr("adresses lisibles", "readable addresses"), tr("non nulles", "non-zero"), z.requests, tr("requêtes", "requests"));
            for r in &z.ranges {
                let preview: Vec<String> = r.values.iter().take(8).map(|v| v.to_string()).collect();
                let more = if r.values.len() > 8 { ", …" } else { "" };
                println!("  {:>5}..{:<5} ({} {}) [{}{}]", r.start, r.end, r.values.len(), tr("valeurs", "values"), preview.join(", "), more);
            }
        }
        for w in &self.write_tests {
            println!("\n{} {} @{}{} {} — {}", tr("Test d'écriture", "Write test"), w.kind, w.address, colon(), if w.ok { "OK" } else { tr("ÉCHEC", "FAILED") }, w.detail);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// Simulated device, adjustable to reproduce field faults.
    #[derive(Default)]
    struct Dev {
        /// Existing holding registers.
        regs: HashMap<u16, u16>,
        /// Absent addresses do not answer (timeout) instead of an exception 0x02.
        silent_invalid: bool,
        /// One request out of `flaky` is lost (timeout), starting with the first.
        flaky: u32,
        /// "Busy" answers (0x06) before answering normally.
        busy: u32,
        /// The device goes silent for good after this number of requests.
        dies_after: Option<u32>,
        calls: u32,
    }

    impl Transport for Dev {
        fn request(&mut self, _unit: u8, pdu: &[u8]) -> Result<Vec<u8>> {
            self.calls += 1;
            if self.dies_after.is_some_and(|n| self.calls > n) {
                return Err(Error::Timeout);
            }
            if self.flaky > 0 && self.calls % self.flaky == 1 {
                return Err(Error::Timeout);
            }
            if self.busy > 0 {
                self.busy -= 1;
                return Ok(vec![pdu[0] | 0x80, 0x06]);
            }
            if pdu[0] != FC_READ_HOLDING {
                return Ok(vec![pdu[0] | 0x80, 0x01]);
            }
            let (fc, addr, qty) = (pdu[0], u16::from_be_bytes([pdu[1], pdu[2]]), u16::from_be_bytes([pdu[3], pdu[4]]));
            let mut out = vec![fc, (qty * 2) as u8];
            for a in addr..addr + qty {
                match self.regs.get(&a) {
                    Some(v) => out.extend(v.to_be_bytes()),
                    None if self.silent_invalid => return Err(Error::Timeout),
                    None => return Ok(vec![fc | 0x82, 0x02]),
                }
            }
            Ok(out)
        }
    }

    fn holding(dev: Dev, max: u32) -> ZoneReport {
        let mut c = Client::new(Box::new(dev), 1);
        let opt = ProbeOptions { max_address: max, zones: vec![Zone::HoldingRegisters], ..Default::default() };
        discover_zone(&mut c, Zone::HoldingRegisters, &opt, &mut |_| {})
    }

    fn spans(z: &ZoneReport) -> Vec<(u16, u16)> {
        z.ranges.iter().map(|r| (r.start, r.end)).collect()
    }

    fn regs(r: impl Iterator<Item = u16>) -> HashMap<u16, u16> {
        r.map(|a| (a, a)).collect()
    }

    #[test]
    fn lost_frames_do_not_abort() {
        // one request out of 4 lost: before, 3 non-consecutive losses with no successful read between
        // them (exceptions) were enough to give up the zone
        let z = holding(Dev { regs: regs((0..50).chain(200..210)), flaky: 4, ..Default::default() }, 300);
        assert!(z.complete, "{}", z.status);
        assert_eq!(spans(&z), vec![(0, 49), (200, 209)]);
    }

    #[test]
    fn silent_invalid_addresses_are_skipped() {
        let z = holding(Dev { regs: regs((0..10).chain(30..35)), silent_invalid: true, ..Default::default() }, 40);
        assert!(z.complete, "{}", z.status);
        assert_eq!(spans(&z), vec![(0, 9), (30, 34)]);
    }

    #[test]
    fn busy_is_retried() {
        let z = holding(Dev { regs: regs(0..10), busy: 3, ..Default::default() }, 10);
        assert!(z.complete, "{}", z.status);
        assert_eq!(spans(&z), vec![(0, 9)]);
    }

    #[test]
    fn dead_device_is_reported_as_partial() {
        let z = holding(Dev { regs: regs(0..1000), dies_after: Some(3), ..Default::default() }, 1000);
        assert!(!z.complete);
        assert!(z.status.contains("interrompue") || z.status.contains("interrupted"), "{}", z.status);
        assert_eq!(spans(&z), vec![(0, 299)], "what was read before the failure is kept");
    }

    #[test]
    fn illegal_function_means_unsupported_only_at_start() {
        let mut c = Client::new(Box::new(Dev::default()), 1);
        let z = discover_zone(&mut c, Zone::Coils, &ProbeOptions::default(), &mut |_| {});
        assert!(z.status.contains("0x01"), "{}", z.status);
        assert_eq!(z.requests, 1);
    }

    #[test]
    fn cancel_stops_early() {
        let ctl = Arc::new(ProbeControl::default());
        ctl.cancel.store(true, Ordering::Relaxed);
        let mut c = Client::new(Box::new(Dev { regs: regs(0..1000), ..Default::default() }), 1);
        let opt = ProbeOptions { control: Some(ctl), ..Default::default() };
        let r = probe(&mut c, "t", &opt, &mut |_| {});
        assert!(r.zones.is_empty());
    }

    #[test]
    fn start_address_is_honoured() {
        let mut c = Client::new(Box::new(Dev { regs: regs(0..2000), ..Default::default() }), 1);
        let opt = ProbeOptions { start_address: 1000, max_address: 1010, ..Default::default() };
        let z = discover_zone(&mut c, Zone::HoldingRegisters, &opt, &mut |_| {});
        assert_eq!(spans(&z), vec![(1000, 1009)]);
    }

    #[test]
    fn progress_reaches_total() {
        let ctl = Arc::new(ProbeControl::default());
        let mut c = Client::new(Box::new(Dev { regs: regs((0..50).chain(200..210)), ..Default::default() }), 1);
        let opt = ProbeOptions { max_address: 300, zones: vec![Zone::HoldingRegisters, Zone::Coils], control: Some(ctl.clone()), ..Default::default() };
        probe(&mut c, "t", &opt, &mut |_| {});
        assert_eq!(ctl.total.load(Ordering::Relaxed), 600);
        assert_eq!(ctl.done.load(Ordering::Relaxed), 600, "each address counted once, unsupported zone included");
        assert_eq!(ctl.found.load(Ordering::Relaxed), 60);
        assert_eq!(ctl.fraction(), 1.0);
    }

    #[test]
    fn pause_holds_requests() {
        let ctl = Arc::new(ProbeControl::default());
        ctl.pause.store(true, Ordering::Relaxed);
        let ctl2 = ctl.clone();
        let t = std::thread::spawn(move || {
            let mut c = Client::new(Box::new(Dev { regs: regs(0..100), ..Default::default() }), 1);
            let opt = ProbeOptions { max_address: 100, zones: vec![Zone::HoldingRegisters], control: Some(ctl2), ..Default::default() };
            probe(&mut c, "t", &opt, &mut |_| {})
        });
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(ctl.done.load(Ordering::Relaxed), 0, "nothing is read during the pause");
        ctl.pause.store(false, Ordering::Relaxed);
        let r = t.join().unwrap();
        assert_eq!(r.zones[0].ranges.len(), 1);
    }

    #[test]
    fn reread_returns_values_and_skips_failures() {
        let mut c = Client::new(Box::new(Dev { regs: regs((0..150).chain(300..310)), ..Default::default() }), 1);
        let mut n = 0;
        let (m, failed) = reread(&mut c, Zone::HoldingRegisters, &[(0, 149), (300, 309), (500, 501)], Duration::ZERO, None, &mut |q| n += q);
        assert_eq!(m.len(), 160);
        assert_eq!(m[&305], 305);
        assert_eq!(failed, 1, "range 500-501 does not exist");
        assert_eq!(n, 162);
    }

    /// Acknowledges FC06 (correct echo) but keeps the old value: the write test must fail.
    struct IgnoresWrites(HashMap<u16, u16>);
    impl Transport for IgnoresWrites {
        fn request(&mut self, _unit: u8, pdu: &[u8]) -> Result<Vec<u8>> {
            let w = |i: usize| u16::from_be_bytes([pdu[i], pdu[i + 1]]);
            match pdu[0] {
                FC_READ_HOLDING => {
                    let mut out = vec![3, (w(3) * 2) as u8];
                    for a in w(1)..w(1) + w(3) {
                        match self.0.get(&a) {
                            Some(v) => out.extend(v.to_be_bytes()),
                            None => return Ok(vec![0x83, 0x02]),
                        }
                    }
                    Ok(out)
                }
                0x06 => Ok(pdu.to_vec()),
                fc => Ok(vec![fc | 0x80, 0x01]),
            }
        }
    }

    #[test]
    fn write_test_fails_when_the_value_is_not_written() {
        let mut c = Client::new(Box::new(IgnoresWrites(HashMap::from([(0, 5), (1, 6)]))), 1);
        let opt = ProbeOptions { max_address: 10, zones: vec![Zone::HoldingRegisters], allow_write: true, ..Default::default() };
        let r = probe(&mut c, "t", &opt, &mut |_| {});
        assert_eq!(r.write_tests.len(), 1);
        let w = &r.write_tests[0];
        assert!(!w.ok, "{w:?}");
        assert!(w.detail.contains('⚠'), "{}", w.detail);
    }
}
