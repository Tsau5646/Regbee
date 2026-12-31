//! Device discovery: IP range (TCP / RTU over TCP) and serial ports (RTU).

use crate::prefs::{colon, tr};
use crate::probe::{discover_zone, ProbeControl, ProbeOptions, Zone};
use crate::protocol::{Client, Error, IdObject, FC_READ_HOLDING};
use crate::transport::{open_serial_client, open_tcp_client, resolve, tcp_connect, Framing, ParityArg};
use anyhow::{bail, Context, Result};
use serde::Serialize;
use std::net::{Ipv4Addr, SocketAddr};
use std::collections::BTreeMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

#[derive(Debug, Clone, Serialize)]
pub struct Found {
    pub transport: String,
    pub target: String,
    pub unit: u8,
    /// What the device answered to the probe (value read or exception).
    pub response: String,
    pub device_id: Option<Vec<IdObject>>,
}

/// Runs `f` on every item with `threads` threads.
pub fn par_for_each<T: Send, F: Fn(T) + Sync>(items: Vec<T>, threads: usize, f: F) {
    let queue = Mutex::new(items.into_iter());
    thread::scope(|s| {
        for _ in 0..threads.max(1) {
            s.spawn(|| loop {
                let item = queue.lock().unwrap_or_else(PoisonError::into_inner).next();
                match item {
                    Some(x) => f(x),
                    None => break,
                }
            });
        }
    });
}

/// Maximum number of IP addresses in one scan.
pub const MAX_HOSTS: u64 = 65_536;

/// "192.168.1.0/24", "10.0.0.5-10.0.0.20", "10.0.0.5-20", "10.0.0.7" (comma-separated).
pub fn parse_hosts(s: &str) -> Result<Vec<Ipv4Addr>> {
    let mut out = Vec::new();
    for part in s.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let (a, b): (u32, u32) = if let Some((ip, len)) = part.split_once('/') {
            let ip: Ipv4Addr = ip.parse().with_context(|| format!("{} {part}", tr("IP invalide :", "invalid IP:")))?;
            let n: u32 = len.parse().with_context(|| format!("{} {part}", tr("masque invalide :", "invalid mask:")))?;
            if !(16..=32).contains(&n) {
                bail!("/{n}{} {}", colon(), tr("masque refusé, utilise entre /16 et /32 (réduis la zone scannée)", "mask rejected, use /16 to /32 (narrow the scanned range)"));
            }
            let size = 1u32 << (32 - n);
            let base = u32::from(ip) & (!0u32 << (32 - n));
            if n <= 30 { (base + 1, base + size - 2) } else { (base, base + size - 1) }
        } else if let Some((a, b)) = part.split_once('-') {
            let a: Ipv4Addr = a.trim().parse().with_context(|| format!("{} {part}", tr("IP invalide :", "invalid IP:")))?;
            let end = match b.trim().parse::<Ipv4Addr>() {
                Ok(full) => u32::from(full),
                Err(_) => {
                    let last: u8 = b.trim().parse().with_context(|| format!("{} {part}", tr("plage invalide :", "invalid range:")))?;
                    (u32::from(a) & !0xff) | last as u32
                }
            };
            (u32::from(a), end)
        } else {
            let ip: Ipv4Addr = part.parse().with_context(|| format!("{} {part}", tr("IP invalide :", "invalid IP:")))?;
            (u32::from(ip), u32::from(ip))
        };
        if b < a {
            bail!("{} {part}", tr("plage inversée :", "reversed range:"));
        }
        // Checked BEFORE building the list: "0.0.0.0-255.255.255.255" would otherwise
        // reserve ~17 GB (4.3 billion addresses) before being rejected.
        if out.len() as u64 + u64::from(b - a) + 1 > MAX_HOSTS {
            bail!("{} (max {MAX_HOSTS})", tr("trop d'hôtes", "too many hosts"));
        }
        out.extend((a..=b).map(Ipv4Addr::from));
    }
    Ok(out)
}

/// "1-10,20,255" -> [1..=10, 20, 255]
pub fn parse_u8_list(s: &str) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    for part in s.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        match part.split_once('-') {
            Some((a, b)) => {
                let (a, b): (u8, u8) = (a.trim().parse()?, b.trim().parse()?);
                if b < a {
                    bail!("{} {part}", tr("plage inversée :", "reversed range:"));
                }
                out.extend(a..=b);
            }
            None => out.push(part.parse()?),
        }
    }
    Ok(out)
}

/// Exceptions sent by a gateway when the target slave is absent or silent
/// (0x0A: path unavailable, 0x0B: target device failed to respond). They prove the gateway
/// is there, not the device.
fn is_gateway_exception(code: u8) -> bool {
    matches!(code, 0x0A | 0x0B)
}

/// Probes one slave address. A valid answer OR an exception proves that a device answers,
/// except gateway exceptions (0x0A / 0x0B), which report precisely its absence.
/// `Ok(None)`: nobody at this address, the link is still usable;
/// `Err(_)`: no usable answer (timeout, unreadable frame…).
fn probe_unit(c: &mut Client) -> std::result::Result<Option<String>, Error> {
    match c.read_regs(FC_READ_HOLDING, 0, 1) {
        Ok(v) => Ok(Some(format!("FC03 @0 = {}", v[0]))),
        Err(Error::Exception(code)) if is_gateway_exception(code) => Ok(None),
        Err(Error::Exception(code)) => Ok(Some(format!("exception 0x{code:02X}"))),
        Err(e) => Err(e),
    }
}

fn make_found(transport: &str, target: String, c: &mut Client, response: String) -> Found {
    Found { transport: transport.into(), target, unit: c.unit, response, device_id: c.read_device_id().ok() }
}

pub struct TcpScanOptions {
    pub port: u16,
    pub units: Vec<u8>,
    pub framing: Framing,
    pub timeout: Duration,
    pub threads: usize,
}

pub fn scan_tcp(hosts: Vec<Ipv4Addr>, opt: &TcpScanOptions, on_found: &(dyn Fn(&Found) + Sync)) -> Vec<Found> {
    scan_tcp_ctl(hosts, opt, None, &|f, _| on_found(f))
}

/// Adds `n` finished attempts to the progress.
fn step(ctl: Option<&ProbeControl>, n: usize) {
    if let Some(c) = ctl {
        c.done.fetch_add(n as u32, Ordering::Relaxed);
    }
}

fn cancelled(ctl: Option<&ProbeControl>) -> bool {
    ctl.is_some_and(|c| c.cancel.load(Ordering::Relaxed))
}

/// Like `scan_tcp`, with stop / progress (one unit = one slave address tried on one host)
/// and a callback that receives the still-open link (to read the found device's table).
pub fn scan_tcp_ctl(hosts: Vec<Ipv4Addr>, opt: &TcpScanOptions, ctl: Option<&ProbeControl>, on_found: &(dyn Fn(&Found, &mut Client) + Sync)) -> Vec<Found> {
    if let Some(c) = ctl {
        c.total.store((hosts.len() * opt.units.len()) as u32, Ordering::Relaxed);
    }
    let results = Mutex::new(Vec::new());
    let label = match opt.framing {
        Framing::Tcp => "tcp",
        Framing::RtuOverTcp => "rtu-over-tcp",
    };
    par_for_each(hosts, opt.threads, |ip| {
        let addr = SocketAddr::from((ip, opt.port));
        // A closed port only costs one connection attempt.
        if cancelled(ctl) || tcp_connect(addr, opt.timeout).is_err() {
            step(ctl, opt.units.len());
            return;
        }
        let mut client: Option<Client> = None;
        for (k, &unit) in opt.units.iter().enumerate() {
            if cancelled(ctl) {
                step(ctl, opt.units.len() - k);
                return;
            }
            let c = match &mut client {
                Some(c) => c,
                None => match open_tcp_client(addr, opt.framing, unit, opt.timeout) {
                    Ok(c) => client.insert(c),
                    Err(_) => {
                        step(ctl, opt.units.len() - k);
                        return;
                    }
                },
            };
            c.unit = unit;
            let r = probe_unit(c);
            step(ctl, 1);
            match r {
                Ok(Some(resp)) => {
                    let f = make_found(label, addr.to_string(), c, resp);
                    on_found(&f, c);
                    results.lock().unwrap_or_else(PoisonError::into_inner).push(f);
                }
                Ok(None) => {} // gateway: slave absent, the connection is still good
                Err(_) => client = None, // stream possibly out of sync: reconnect
            }
        }
    });
    let mut v = results.into_inner().unwrap_or_else(PoisonError::into_inner);
    v.sort_by(|a, b| (&a.target, a.unit).cmp(&(&b.target, b.unit)));
    v
}

pub struct SerialScanOptions {
    pub bauds: Vec<u32>,
    pub parities: Vec<ParityArg>,
    pub stop_bits: Vec<u8>,
    pub units: Vec<u8>,
    pub timeout: Duration,
}

/// Serial ports (no libudev on Linux: reads /sys).
pub fn list_serial_ports() -> Vec<String> {
    let mut v: Vec<String> = serialport::available_ports()
        .map(|p| p.into_iter().map(|i| i.port_name).collect())
        .unwrap_or_default();
    v.sort();
    v
}

/// Serial ports of this computer at a given moment.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct SerialPorts {
    pub names: Vec<String>,
    /// Readable name of each USB adapter, e.g. "Moxa UPort 1150 (USB)".
    pub labels: std::collections::HashMap<String, String>,
}

/// Lists the ports and names the USB adapters, without opening any. `None`: the OS gave no answer.
pub fn detect_serial_ports() -> Option<SerialPorts> {
    let mut r = SerialPorts::default();
    for i in serialport::available_ports().ok()? {
        if let serialport::SerialPortType::UsbPort(u) = &i.port_type {
            let name = usb_name(u.manufacturer.as_deref(), u.product.as_deref()).unwrap_or_else(|| format!("{:04x}:{:04x}", u.vid, u.pid));
            r.labels.insert(i.port_name.clone(), format!("{name} (USB)"));
        }
        r.names.push(i.port_name);
    }
    r.names.sort();
    Some(r)
}

fn usb_name(manufacturer: Option<&str>, product: Option<&str>) -> Option<String> {
    let clean = |s: Option<&str>| s.map(str::trim).filter(|x| !x.is_empty()).map(str::to_string);
    match (clean(manufacturer), clean(product)) {
        (Some(mf), Some(pr)) if !pr.to_lowercase().contains(&mf.to_lowercase()) => Some(format!("{mf} {pr}")),
        (_, Some(pr)) => Some(pr),
        (mf, None) => mf,
    }
}

pub fn scan_serial(ports: Vec<String>, opt: &SerialScanOptions, on_found: &(dyn Fn(&Found) + Sync)) -> Vec<Found> {
    scan_serial_ctl(ports, opt, None, &|f, _| on_found(f)).0
}

/// Like `scan_serial`, with stop / progress (one unit = one slave address tried with one
/// setting) and a callback that receives the still-open link. Also returns the ports that
/// could not be opened (permissions, port in use…).
pub fn scan_serial_ctl(ports: Vec<String>, opt: &SerialScanOptions, ctl: Option<&ProbeControl>, on_found: &(dyn Fn(&Found, &mut Client) + Sync)) -> (Vec<Found>, Vec<(String, String)>) {
    let per_port = opt.bauds.len() * opt.parities.len() * opt.stop_bits.len() * opt.units.len();
    if let Some(c) = ctl {
        c.total.store((ports.len() * per_port) as u32, Ordering::Relaxed);
    }
    let results = Mutex::new(Vec::new());
    let failed = Mutex::new(Vec::new());
    let n = ports.len();
    par_for_each(ports, n, |port| {
        let mut left = per_port;
        for &baud in &opt.bauds {
            for &parity in &opt.parities {
                for &stop in &opt.stop_bits {
                    if cancelled(ctl) {
                        step(ctl, left);
                        return;
                    }
                    let mut c = match open_serial_client(&port, baud, parity, stop, 1, opt.timeout) {
                        Ok(c) => c,
                        Err(e) => {
                            eprintln!("  ! {port}{} {}", colon(), tr("ouverture impossible (droits ? port occupé ?)", "cannot open (permissions? port in use?)"));
                            failed.lock().unwrap_or_else(PoisonError::into_inner).push((port.clone(), e.to_string()));
                            step(ctl, left);
                            return;
                        }
                    };
                    for &unit in &opt.units {
                        if cancelled(ctl) {
                            step(ctl, left);
                            return;
                        }
                        c.unit = unit;
                        let r = probe_unit(&mut c);
                        step(ctl, 1);
                        left -= 1;
                        if let Ok(Some(resp)) = r {
                            let target = format!("{port} @ {baud} 8{}{stop}", parity.label());
                            let f = make_found("rtu", target, &mut c, resp);
                            on_found(&f, &mut c);
                            results.lock().unwrap_or_else(PoisonError::into_inner).push(f);
                        }
                    }
                }
            }
        }
    });
    (results.into_inner().unwrap_or_else(PoisonError::into_inner), failed.into_inner().unwrap_or_else(PoisonError::into_inner))
}

// ------------------------------------------------------------------ table of a found device

/// Address ranges (wire addresses): "0-100, 3000-3200", hex accepted ("0x0BB8-0x0C80"),
/// single address ("15"). Bounds included.
pub fn parse_ranges(s: &str) -> Result<Vec<(u16, u16)>> {
    let num = |t: &str| -> Result<u16> {
        let t = t.trim();
        let v = if let Some(h) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) { u32::from_str_radix(h, 16) } else { t.parse::<u32>() };
        let v = v.with_context(|| format!("{} {t}", tr("adresse invalide :", "invalid address:")))?;
        if v > 65535 {
            bail!("{} {v} {}", tr("adresse", "address"), tr("hors plage (0 à 65535)", "out of range (0 to 65535)"));
        }
        Ok(v as u16)
    };
    let mut out = Vec::new();
    for part in s.split([',', ';']).map(str::trim).filter(|p| !p.is_empty()) {
        let part = part.replace(['–', '—'], "-");
        let (a, b) = match part.split_once('-') {
            Some((a, b)) => (num(a)?, num(b)?),
            None => {
                let a = num(&part)?;
                (a, a)
            }
        };
        if b < a {
            bail!("{} {a}-{b}", tr("plage à l'envers :", "reversed range:"));
        }
        out.push((a, b));
    }
    if out.is_empty() {
        bail!("{}", tr("aucune plage", "no range"));
    }
    Ok(out)
}

/// What answers in one zone of a found device.
#[derive(Debug, Clone)]
pub struct ZoneMap {
    pub zone: Zone,
    /// Requested ranges (wire addresses, inclusive).
    pub asked: Vec<(u16, u16)>,
    /// Readable addresses and their value.
    pub values: BTreeMap<u16, u16>,
    /// The device does not support this zone (exception 0x01, illegal function).
    pub refused: bool,
}

impl ZoneMap {
    pub fn nonzero(&self) -> usize {
        self.values.values().filter(|v| **v != 0).count()
    }
}

/// Reads the requested ranges in each zone (read-only, same rules as the table scan).
pub fn read_table(c: &mut Client, zones: &[(Zone, Vec<(u16, u16)>)], delay: Duration, ctl: Option<Arc<ProbeControl>>) -> Vec<ZoneMap> {
    let mut out = Vec::new();
    for (zone, asked) in zones {
        let mut values = BTreeMap::new();
        let mut unsupported = false;
        for &(a, b) in asked {
            if cancelled(ctl.as_deref()) {
                break;
            }
            let opt = ProbeOptions { start_address: a as u32, max_address: b as u32 + 1, delay, zones: vec![*zone], allow_write: false, granularity: 1, control: ctl.clone() };
            let rep = discover_zone(c, *zone, &opt, &mut |_| {});
            unsupported |= rep.status.contains("0x01");
            for r in &rep.ranges {
                for (k, v) in r.values.iter().enumerate() {
                    values.insert(r.start.wrapping_add(k as u16), *v);
                }
            }
        }
        let refused = unsupported && values.is_empty();
        out.push(ZoneMap { zone: *zone, asked: asked.clone(), values, refused });
    }
    out
}

// ------------------------------------------------------------------ duration estimates

/// Duration of an unanswered serial attempt: timeout + sending the request
/// (8 characters of 11 bits) + end-of-frame silence (3.5 characters).
pub fn serial_attempt_secs(baud: u32, timeout: Duration) -> f64 {
    timeout.as_secs_f64() + 11.5 * 11.0 / baud.max(1) as f64
}

/// Worst-case duration of a serial scan (no device answers): speeds × settings × addresses,
/// plus reopening the port for each setting.
pub fn estimate_serial_secs(bauds: &[u32], settings: usize, units: usize, timeout: Duration) -> f64 {
    bauds.iter().map(|&b| settings as f64 * (0.05 + units as f64 * serial_attempt_secs(b, timeout))).sum()
}

/// Worst-case duration of a network scan: silent hosts handled `threads` at a time.
pub fn estimate_tcp_secs(hosts: usize, threads: usize, timeout: Duration) -> f64 {
    hosts.div_ceil(threads.max(1)) as f64 * timeout.as_secs_f64()
}

// ------------------------------------------------------------------ useful ports

/// System serial port that is never an RS-485 adapter (Bluetooth, Mac debug consoles),
/// or a "/dev/tty.*" duplicate of a "/dev/cu.*" (on a Mac, "cu" is the one to open).
pub fn is_noise_port(p: &str, all: &[String]) -> bool {
    let low = p.to_lowercase();
    if ["bluetooth", "debug-console", "wlan-debug", "airpods", "wireless"].iter().any(|k| low.contains(k)) {
        return true;
    }
    p.strip_prefix("/dev/tty.").is_some_and(|rest| all.iter().any(|q| q == &format!("/dev/cu.{rest}")))
}

/// Ports worth offering: the USB adapters plugged in, or without any, the other ports except the noise.
pub fn useful_ports(p: &SerialPorts) -> Vec<String> {
    let kept: Vec<String> = p.names.iter().filter(|n| !is_noise_port(n, &p.names)).cloned().collect();
    let usb: Vec<String> = kept.iter().filter(|n| p.labels.contains_key(*n)).cloned().collect();
    if usb.is_empty() { kept } else { usb }
}

pub fn resolve_or_err(s: &str) -> Result<SocketAddr> {
    resolve(s).map_err(|e| anyhow::anyhow!("{e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{Result as PResult, Transport};
    use std::time::Instant;

    #[test]
    fn huge_ranges_rejected_without_allocating() {
        let t = Instant::now();
        assert!(parse_hosts("0.0.0.0-255.255.255.255").is_err());
        assert!(parse_hosts("10.0.0.0-10.255.255.255").is_err());
        // two ranges acceptable on their own, too large together
        assert!(parse_hosts("10.0.0.0-10.0.255.255,10.1.0.0-10.1.0.1").is_err());
        assert!(t.elapsed() < Duration::from_millis(100), "the refusal must be immediate: {:?}", t.elapsed());
        assert_eq!(parse_hosts("10.0.0.0-10.0.255.255").unwrap().len(), 65_536);
    }

    /// Simulated slave answering with a given exception.
    struct Exc(u8);
    impl Transport for Exc {
        fn request(&mut self, _unit: u8, pdu: &[u8]) -> PResult<Vec<u8>> {
            Ok(vec![pdu[0] | 0x80, self.0])
        }
    }

    #[test]
    fn gateway_exceptions_mean_no_device() {
        let probe = |code| probe_unit(&mut Client::new(Box::new(Exc(code)), 1)).unwrap();
        assert_eq!(probe(0x0A), None, "gateway: path unavailable");
        assert_eq!(probe(0x0B), None, "gateway: silent slave");
        assert!(probe(0x02).is_some(), "illegal address: the device did answer");
        assert!(probe(0x01).is_some(), "illegal function: the device did answer");
    }

    #[test]
    fn address_ranges() {
        assert_eq!(parse_ranges("0-100, 3000-3200").unwrap(), vec![(0, 100), (3000, 3200)]);
        assert_eq!(parse_ranges("0x0BB8-0x0C80").unwrap(), vec![(3000, 3200)]);
        assert_eq!(parse_ranges("15; 20–22").unwrap(), vec![(15, 15), (20, 22)]);
        assert!(parse_ranges("10-5").is_err());
        assert!(parse_ranges("0-70000").is_err());
        assert!(parse_ranges(" ").is_err());
        assert!(parse_ranges("abc").is_err());
    }

    #[test]
    fn mac_noise_ports_hidden() {
        let all: Vec<String> = ["/dev/cu.usbserial-220", "/dev/tty.usbserial-220", "/dev/cu.Bluetooth-Incoming-Port", "/dev/cu.debug-console", "/dev/tty.wlan-debug", "/dev/ttyUSB0", "COM3"].iter().map(|s| s.to_string()).collect();
        let kept: Vec<&String> = all.iter().filter(|p| !is_noise_port(p, &all)).collect();
        assert_eq!(kept, vec!["/dev/cu.usbserial-220", "/dev/ttyUSB0", "COM3"]);
    }

    #[test]
    fn only_adapters_offered_when_one_is_plugged() {
        let mut p = SerialPorts { names: ["/dev/cu.Bluetooth-Incoming-Port", "/dev/cu.UPort-1", "/dev/cu.other", "/dev/tty.UPort-1"].iter().map(|s| s.to_string()).collect(), ..Default::default() };
        // no USB adapter: an internal port may be the RS-485 one
        assert_eq!(useful_ports(&p), vec!["/dev/cu.UPort-1", "/dev/cu.other"]);
        for n in ["/dev/cu.UPort-1", "/dev/tty.UPort-1"] {
            p.labels.insert(n.into(), "UPort 1150 (USB)".into());
        }
        assert_eq!(useful_ports(&p), vec!["/dev/cu.UPort-1"]);
        assert_eq!(usb_name(Some("Moxa"), Some("UPort 1150")).as_deref(), Some("Moxa UPort 1150"));
        assert_eq!(usb_name(Some("FTDI"), Some("FTDI USB-RS485")).as_deref(), Some("FTDI USB-RS485"));
        assert_eq!(usb_name(Some(" "), None), None);
    }

    #[test]
    fn duration_estimates() {
        // 2 speeds × 2 parities × 20 addresses at 200 ms: a little over 16 s
        let t = estimate_serial_secs(&[9600, 19200], 2, 20, Duration::from_millis(200));
        assert!((16.0..20.0).contains(&t), "{t}");
        assert_eq!(estimate_tcp_secs(256, 64, Duration::from_millis(500)), 2.0);
    }

    /// Simulated slave: holding registers 0 to 49 (value = address), the rest refused (0x02);
    /// other functions are not handled (0x01).
    struct Regs;
    impl Transport for Regs {
        fn request(&mut self, _unit: u8, pdu: &[u8]) -> PResult<Vec<u8>> {
            if pdu[0] != 3 {
                return Ok(vec![pdu[0] | 0x80, 1]);
            }
            let (a, n) = (u16::from_be_bytes([pdu[1], pdu[2]]), u16::from_be_bytes([pdu[3], pdu[4]]));
            if a as u32 + n as u32 > 50 {
                return Ok(vec![0x83, 2]);
            }
            let mut r = vec![3, (n * 2) as u8];
            for k in a..a + n {
                r.extend_from_slice(&k.to_be_bytes());
            }
            Ok(r)
        }
    }

    #[test]
    fn table_of_a_found_device() {
        let mut c = Client::new(Box::new(Regs), 1);
        let zones = vec![(Zone::HoldingRegisters, parse_ranges("0-9, 40-60").unwrap()), (Zone::InputRegisters, vec![(0, 9)])];
        let m = read_table(&mut c, &zones, Duration::ZERO, None);
        assert_eq!(m[0].values.len(), 20, "0-9 and 40-49");
        assert_eq!(m[0].values.get(&45), Some(&45));
        assert_eq!(m[0].nonzero(), 19, "address 0 holds 0");
        assert!(!m[0].refused);
        assert!(m[1].refused, "FC04 not supported");
        assert!(m[1].values.is_empty());
    }
}
