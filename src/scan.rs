//! Découverte d'appareils : plage IP (TCP / RTU over TCP) et ports série (RTU).

use crate::protocol::{Client, Error, IdObject, FC_READ_HOLDING};
use crate::transport::{open_serial_client, open_tcp_client, resolve, tcp_connect, Framing, ParityArg};
use anyhow::{bail, Context, Result};
use serde::Serialize;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

#[derive(Debug, Clone, Serialize)]
pub struct Found {
    pub transport: String,
    pub target: String,
    pub unit: u8,
    /// Ce que l'appareil a répondu au sondage (valeur lue ou exception).
    pub response: String,
    pub device_id: Option<Vec<IdObject>>,
}

/// Exécute `f` sur chaque élément avec `threads` threads.
pub fn par_for_each<T: Send, F: Fn(T) + Sync>(items: Vec<T>, threads: usize, f: F) {
    let queue = Mutex::new(items.into_iter());
    thread::scope(|s| {
        for _ in 0..threads.max(1) {
            s.spawn(|| loop {
                let item = queue.lock().unwrap().next();
                match item {
                    Some(x) => f(x),
                    None => break,
                }
            });
        }
    });
}

/// Nombre maximal d'adresses IP dans un scan.
pub const MAX_HOSTS: u64 = 65_536;

/// "192.168.1.0/24", "10.0.0.5-10.0.0.20", "10.0.0.5-20", "10.0.0.7" (séparés par des virgules).
pub fn parse_hosts(s: &str) -> Result<Vec<Ipv4Addr>> {
    let mut out = Vec::new();
    for part in s.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let (a, b): (u32, u32) = if let Some((ip, len)) = part.split_once('/') {
            let ip: Ipv4Addr = ip.parse().with_context(|| format!("IP invalide : {part}"))?;
            let n: u32 = len.parse().with_context(|| format!("masque invalide : {part}"))?;
            if !(16..=32).contains(&n) {
                bail!("masque /{n} refusé : utilise entre /16 et /32 (réduis la zone scannée)");
            }
            let size = 1u32 << (32 - n);
            let base = u32::from(ip) & (!0u32 << (32 - n));
            if n <= 30 { (base + 1, base + size - 2) } else { (base, base + size - 1) }
        } else if let Some((a, b)) = part.split_once('-') {
            let a: Ipv4Addr = a.trim().parse().with_context(|| format!("IP invalide : {part}"))?;
            let end = match b.trim().parse::<Ipv4Addr>() {
                Ok(full) => u32::from(full),
                Err(_) => {
                    let last: u8 = b.trim().parse().with_context(|| format!("plage invalide : {part}"))?;
                    (u32::from(a) & !0xff) | last as u32
                }
            };
            (u32::from(a), end)
        } else {
            let ip: Ipv4Addr = part.parse().with_context(|| format!("IP invalide : {part}"))?;
            (u32::from(ip), u32::from(ip))
        };
        if b < a {
            bail!("plage inversée : {part}");
        }
        // Contrôle AVANT de construire la liste : « 0.0.0.0-255.255.255.255 » ferait sinon
        // réserver ~17 Go (4,3 milliards d'adresses) avant d'être refusé.
        if out.len() as u64 + u64::from(b - a) + 1 > MAX_HOSTS {
            bail!("trop d'hôtes (max {MAX_HOSTS})");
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
                    bail!("plage inversée : {part}");
                }
                out.extend(a..=b);
            }
            None => out.push(part.parse()?),
        }
    }
    Ok(out)
}

/// Exceptions renvoyées par une passerelle quand l'esclave visé est absent ou muet
/// (0x0A : chemin indisponible, 0x0B : appareil cible sans réponse). Elles prouvent que la
/// passerelle est là, pas l'appareil.
fn is_gateway_exception(code: u8) -> bool {
    matches!(code, 0x0A | 0x0B)
}

/// Sonde une adresse esclave. Une réponse valide OU une exception prouve qu'un appareil répond,
/// sauf les exceptions de passerelle (0x0A / 0x0B), qui signalent justement son absence.
/// `Ok(None)` : personne à cette adresse, la liaison reste utilisable ;
/// `Err(_)` : pas de réponse exploitable (délai dépassé, trame illisible…).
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
    let results = Mutex::new(Vec::new());
    let label = match opt.framing {
        Framing::Tcp => "tcp",
        Framing::RtuOverTcp => "rtu-over-tcp",
    };
    par_for_each(hosts, opt.threads, |ip| {
        let addr = SocketAddr::from((ip, opt.port));
        // Un port fermé ne coûte qu'une tentative de connexion.
        if tcp_connect(addr, opt.timeout).is_err() {
            return;
        }
        let mut client: Option<Client> = None;
        for &unit in &opt.units {
            if client.is_none() {
                match open_tcp_client(addr, opt.framing, unit, opt.timeout) {
                    Ok(c) => client = Some(c),
                    Err(_) => return,
                }
            }
            let c = client.as_mut().unwrap();
            c.unit = unit;
            match probe_unit(c) {
                Ok(Some(resp)) => {
                    let f = make_found(label, addr.to_string(), c, resp);
                    on_found(&f);
                    results.lock().unwrap().push(f);
                }
                Ok(None) => {} // passerelle : esclave absent, la connexion reste bonne
                Err(_) => client = None, // flux possiblement désynchronisé : on reconnecte
            }
        }
    });
    let mut v = results.into_inner().unwrap();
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

/// Liste des ports série (sans libudev sous Linux : lecture de /sys).
pub fn list_serial_ports() -> Vec<String> {
    let mut v: Vec<String> = serialport::available_ports()
        .map(|p| p.into_iter().map(|i| i.port_name).collect())
        .unwrap_or_default();
    v.sort();
    v
}

/// Nom lisible de chaque port série (produit USB, ex. « Moxa UPort 1150 (USB) »), quand le système le fournit.
pub fn serial_port_labels() -> std::collections::HashMap<String, String> {
    let mut m = std::collections::HashMap::new();
    for i in serialport::available_ports().unwrap_or_default() {
        if let serialport::SerialPortType::UsbPort(u) = i.port_type {
            let name = match (u.manufacturer.as_deref().map(str::trim).filter(|x| !x.is_empty()), u.product.as_deref().map(str::trim).filter(|x| !x.is_empty())) {
                (Some(mf), Some(pr)) if pr.to_lowercase().contains(&mf.to_lowercase()) => Some(pr.to_string()),
                (Some(mf), Some(pr)) => Some(format!("{mf} {pr}")),
                (None, Some(pr)) => Some(pr.to_string()),
                (Some(mf), None) => Some(mf.to_string()),
                _ => None,
            };
            if let Some(n) = name {
                m.insert(i.port_name, format!("{n} (USB)"));
            }
        }
    }
    m
}

pub fn scan_serial(ports: Vec<String>, opt: &SerialScanOptions, on_found: &(dyn Fn(&Found) + Sync)) -> Vec<Found> {
    let results = Mutex::new(Vec::new());
    let n = ports.len();
    par_for_each(ports, n, |port| {
        for &baud in &opt.bauds {
            for &parity in &opt.parities {
                for &stop in &opt.stop_bits {
                    let Ok(mut c) = open_serial_client(&port, baud, parity, stop, 1, opt.timeout) else {
                        eprintln!("  ! {port} : ouverture impossible (droits ? port occupé ?)");
                        return;
                    };
                    for &unit in &opt.units {
                        c.unit = unit;
                        if let Ok(Some(resp)) = probe_unit(&mut c) {
                            let target = format!("{port} @ {baud} 8{}{stop}", parity.label());
                            let f = make_found("rtu", target, &mut c, resp);
                            on_found(&f);
                            results.lock().unwrap().push(f);
                        }
                    }
                }
            }
        }
    });
    results.into_inner().unwrap()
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
        // deux plages acceptables séparément, trop grandes ensemble
        assert!(parse_hosts("10.0.0.0-10.0.255.255,10.1.0.0-10.1.0.1").is_err());
        assert!(t.elapsed() < Duration::from_millis(100), "le refus doit être immédiat : {:?}", t.elapsed());
        assert_eq!(parse_hosts("10.0.0.0-10.0.255.255").unwrap().len(), 65_536);
    }

    /// Esclave simulé qui répond par une exception donnée.
    struct Exc(u8);
    impl Transport for Exc {
        fn request(&mut self, _unit: u8, pdu: &[u8]) -> PResult<Vec<u8>> {
            Ok(vec![pdu[0] | 0x80, self.0])
        }
    }

    #[test]
    fn gateway_exceptions_mean_no_device() {
        let probe = |code| probe_unit(&mut Client::new(Box::new(Exc(code)), 1)).unwrap();
        assert_eq!(probe(0x0A), None, "passerelle : chemin indisponible");
        assert_eq!(probe(0x0B), None, "passerelle : esclave muet");
        assert!(probe(0x02).is_some(), "adresse illégale : l'appareil a bien répondu");
        assert!(probe(0x01).is_some(), "fonction illégale : l'appareil a bien répondu");
    }
}
