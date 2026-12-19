//! Primitives du protocole Modbus : erreurs, CRC, client haut niveau.

use serde::Serialize;
use std::fmt;
use std::io;

pub const FC_READ_COILS: u8 = 0x01;
pub const FC_READ_DISCRETE: u8 = 0x02;
pub const FC_READ_HOLDING: u8 = 0x03;
pub const FC_READ_INPUT: u8 = 0x04;
pub const FC_WRITE_COIL: u8 = 0x05;
pub const FC_WRITE_REG: u8 = 0x06;
pub const FC_WRITE_REGS: u8 = 0x10;
pub const FC_ENCAPSULATED: u8 = 0x2B;

#[derive(Debug)]
pub enum Error {
    Timeout,
    Io(io::Error),
    /// Réponse d'exception Modbus (le code est celui de l'appareil).
    Exception(u8),
    Protocol(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Timeout => write!(f, "{}", crate::prefs::tr("délai dépassé", "timeout")),
            Error::Io(e) => write!(f, "{} : {e}", crate::prefs::tr("erreur E/S", "I/O error")),
            Error::Exception(c) => write!(f, "exception 0x{c:02X} ({})", exception_name(*c)),
            Error::Protocol(s) => write!(f, "{} : {s}", crate::prefs::tr("erreur de protocole", "protocol error")),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        match e.kind() {
            io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => Error::Timeout,
            _ => Error::Io(e),
        }
    }
}

pub fn exception_name(code: u8) -> &'static str {
    match code {
        0x01 => crate::prefs::tr("fonction illégale", "illegal function"),
        0x02 => crate::prefs::tr("adresse de donnée illégale", "illegal data address"),
        0x03 => crate::prefs::tr("valeur de donnée illégale", "illegal data value"),
        0x04 => crate::prefs::tr("défaillance de l'esclave", "slave device failure"),
        0x05 => crate::prefs::tr("acquittement", "acknowledge"),
        0x06 => crate::prefs::tr("esclave occupé", "slave device busy"),
        0x08 => crate::prefs::tr("erreur de parité mémoire", "memory parity error"),
        0x0A => crate::prefs::tr("passerelle : chemin indisponible", "gateway: path unavailable"),
        0x0B => crate::prefs::tr("passerelle : appareil cible sans réponse", "gateway: target device failed to respond"),
        _ => crate::prefs::tr("inconnue", "unknown"),
    }
}

pub fn crc16(data: &[u8]) -> u16 {
    let mut crc: u16 = 0xFFFF;
    for &b in data {
        crc ^= b as u16;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xA001 } else { crc >> 1 };
        }
    }
    crc
}

/// Un transport échange un PDU (code fonction + données) avec un esclave.
pub trait Transport: Send {
    fn request(&mut self, unit: u8, pdu: &[u8]) -> Result<Vec<u8>>;
}

#[derive(Debug, Clone, Serialize)]
pub struct IdObject {
    pub id: u8,
    pub name: String,
    pub value: String,
}

fn id_object_name(id: u8) -> &'static str {
    match id {
        0 => "VendorName",
        1 => "ProductCode",
        2 => "MajorMinorRevision",
        3 => "VendorUrl",
        4 => "ProductName",
        5 => "ModelName",
        6 => "UserApplicationName",
        _ => "Extended",
    }
}

/// Un échange requête / réponse, pour le journal. Les octets sont ceux du PDU Modbus (code fonction + données).
#[derive(Debug, Clone)]
pub struct Exchange {
    pub at: std::time::SystemTime,
    pub unit: u8,
    pub request: Vec<u8>,
    /// Réponse reçue (y compris une réponse d'exception) ; `None` si rien n'est revenu.
    pub response: Option<Vec<u8>>,
    pub error: Option<String>,
    pub ms: f64,
}

/// Résumé lisible d'une requête : « FC03 @0 ×2 », « FC06 @5 = 1234 ».
pub fn describe_request(pdu: &[u8]) -> String {
    let w = |i: usize| pdu.get(i..i + 2).map(|b| u16::from_be_bytes([b[0], b[1]]));
    match (pdu.first().copied(), w(1), w(3)) {
        (Some(fc @ 0x01..=0x04), Some(a), Some(n)) => format!("FC{fc:02} @{a} ×{n}"),
        (Some(fc @ (0x05 | 0x06)), Some(a), Some(v)) => format!("✎ FC{fc:02} @{a} = {v}"),
        (Some(0x10), Some(a), Some(n)) => format!("✎ FC16 @{a} ×{n}"),
        (Some(fc), _, _) => format!("FC{fc:02X}"),
        (None, _, _) => String::new(),
    }
}

pub struct Client {
    transport: Box<dyn Transport>,
    pub unit: u8,
    /// Reçoit chaque échange (journal). `None` : rien n'est enregistré.
    pub sink: Option<Box<dyn Fn(Exchange) + Send>>,
    /// Numérotation des adresses vue par l'utilisateur : 0 = adresse sur le fil (défaut),
    /// 1 = numérotation « manuel » où le premier registre est le n° 1 (adresse sur le fil = adresse - 1).
    pub address_base: u16,
}

impl Client {
    pub fn new(transport: Box<dyn Transport>, unit: u8) -> Self {
        Self { transport, unit, sink: None, address_base: 0 }
    }

    /// Convertit une adresse « utilisateur » en adresse sur le fil.
    fn wire(&self, addr: u16) -> Result<u16> {
        addr.checked_sub(self.address_base)
            .ok_or_else(|| Error::Protocol(format!("{} {addr} {} {}", crate::prefs::tr("adresse", "address"), crate::prefs::tr("invalide : la numérotation commence à", "invalid: numbering starts at"), self.address_base)))
    }

    /// Envoie un PDU et renvoie la réponse, en convertissant les exceptions en erreurs.
    pub fn call(&mut self, pdu: &[u8]) -> Result<Vec<u8>> {
        let at = std::time::SystemTime::now();
        let t0 = std::time::Instant::now();
        let resp = self.transport.request(self.unit, pdu);
        let (raw, result) = match resp {
            Ok(r) => {
                let v = Self::validate(pdu, &r);
                (Some(r.clone()), v.map(|_| r))
            }
            Err(e) => (None, Err(e)),
        };
        if let Some(sink) = &self.sink {
            sink(Exchange { at, unit: self.unit, request: pdu.to_vec(), response: raw, error: result.as_ref().err().map(|e| e.to_string()), ms: t0.elapsed().as_secs_f64() * 1000.0 });
        }
        result
    }

    fn validate(pdu: &[u8], resp: &[u8]) -> Result<()> {
        if resp.is_empty() {
            return Err(Error::Protocol(crate::prefs::tr("réponse vide", "empty response").into()));
        }
        if resp[0] == pdu[0] | 0x80 {
            return Err(Error::Exception(*resp.get(1).unwrap_or(&0)));
        }
        if resp[0] != pdu[0] {
            return Err(Error::Protocol(format!(
                "{} 0x{:02X} ({} 0x{:02X})",
                crate::prefs::tr("code fonction inattendu", "unexpected function code"), resp[0], crate::prefs::tr("attendu", "expected"), pdu[0]
            )));
        }
        Ok(())
    }

    fn read_pdu(fc: u8, addr: u16, qty: u16) -> [u8; 5] {
        [fc, (addr >> 8) as u8, addr as u8, (qty >> 8) as u8, qty as u8]
    }

    /// FC 01 / 02.
    pub fn read_bits(&mut self, fc: u8, addr: u16, qty: u16) -> Result<Vec<bool>> {
        let r = self.call(&Self::read_pdu(fc, self.wire(addr)?, qty))?;
        let expected = (qty as usize + 7) / 8;
        if r.len() < 2 || r[1] as usize != expected || r.len() != 2 + expected {
            return Err(Error::Protocol(crate::prefs::tr("longueur de réponse incohérente", "inconsistent response length").into()));
        }
        Ok((0..qty as usize).map(|i| r[2 + i / 8] >> (i % 8) & 1 == 1).collect())
    }

    /// FC 03 / 04.
    pub fn read_regs(&mut self, fc: u8, addr: u16, qty: u16) -> Result<Vec<u16>> {
        let r = self.call(&Self::read_pdu(fc, self.wire(addr)?, qty))?;
        if r.len() < 2 || r[1] as usize != qty as usize * 2 || r.len() != 2 + qty as usize * 2 {
            return Err(Error::Protocol(crate::prefs::tr("longueur de réponse incohérente", "inconsistent response length").into()));
        }
        Ok(r[2..].chunks(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect())
    }

    pub fn write_single_coil(&mut self, addr: u16, value: bool) -> Result<()> {
        let v: u16 = if value { 0xFF00 } else { 0 };
        let addr = self.wire(addr)?;
        self.call(&[FC_WRITE_COIL, (addr >> 8) as u8, addr as u8, (v >> 8) as u8, v as u8])
            .map(|_| ())
    }

    pub fn write_single_reg(&mut self, addr: u16, value: u16) -> Result<()> {
        let addr = self.wire(addr)?;
        self.call(&[FC_WRITE_REG, (addr >> 8) as u8, addr as u8, (value >> 8) as u8, value as u8])
            .map(|_| ())
    }

    /// FC 16 : écrit plusieurs registres consécutifs.
    pub fn write_multiple_regs(&mut self, addr: u16, values: &[u16]) -> Result<()> {
        let addr = self.wire(addr)?;
        let mut pdu = vec![FC_WRITE_REGS, (addr >> 8) as u8, addr as u8, (values.len() >> 8) as u8, values.len() as u8, (values.len() * 2) as u8];
        pdu.extend(values.iter().flat_map(|v| v.to_be_bytes()));
        self.call(&pdu).map(|_| ())
    }

    /// FC 0x2B / MEI 0x0E : identification de l'appareil (niveau « basic »).
    pub fn read_device_id(&mut self) -> Result<Vec<IdObject>> {
        let mut out = Vec::new();
        let mut obj = 0u8;
        for _ in 0..16 {
            let r = self.call(&[FC_ENCAPSULATED, 0x0E, 0x01, obj])?;
            if r.len() < 7 || r[1] != 0x0E {
                return Err(Error::Protocol(crate::prefs::tr("réponse d'identification invalide", "invalid identification response").into()));
            }
            let more = r[4] == 0xFF;
            let next = r[5];
            let count = r[6] as usize;
            let mut i = 7;
            for _ in 0..count {
                if i + 2 > r.len() {
                    return Err(Error::Protocol(crate::prefs::tr("objet d'identification tronqué", "truncated identification object").into()));
                }
                let (id, len) = (r[i], r[i + 1] as usize);
                if i + 2 + len > r.len() {
                    return Err(Error::Protocol(crate::prefs::tr("objet d'identification tronqué", "truncated identification object").into()));
                }
                let value = String::from_utf8_lossy(&r[i + 2..i + 2 + len]).into_owned();
                out.push(IdObject { id, name: id_object_name(id).to_string(), value });
                i += 2 + len;
            }
            if !more {
                break;
            }
            obj = next;
        }
        Ok(out)
    }
}
