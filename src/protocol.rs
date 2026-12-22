//! Modbus protocol primitives: errors, CRC, high-level client.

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
    /// Modbus exception response (code sent by the device).
    Exception(u8),
    Protocol(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Timeout => write!(f, "{}", crate::prefs::tr("délai dépassé", "timeout")),
            Error::Io(e) => write!(f, "{} {e}", crate::prefs::tr("erreur E/S :", "I/O error:")),
            Error::Exception(c) => write!(f, "exception 0x{c:02X} ({})", exception_name(*c)),
            Error::Protocol(s) => write!(f, "{} {s}", crate::prefs::tr("erreur de protocole :", "protocol error:")),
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

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02X}")).collect::<Vec<_>>().join(" ")
}

/// CRC-16/MODBUS (poly 0xA001 reflected, init 0xFFFF). Sent low byte first.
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

/// A transport exchanges a PDU (function code + data) with a slave.
pub trait Transport: Send {
    /// Is a request to this unit a broadcast (nothing comes back)? Only on serial-line framing:
    /// with Modbus TCP, unit 0 usually means the device itself.
    fn broadcasts(&self, _unit: u8) -> bool {
        false
    }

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

/// One request/response exchange, for the log. Bytes are the Modbus PDU (function code + data).
#[derive(Debug, Clone)]
pub struct Exchange {
    pub at: std::time::SystemTime,
    pub unit: u8,
    pub request: Vec<u8>,
    /// Response received (including an exception response); `None` if nothing came back.
    pub response: Option<Vec<u8>>,
    pub error: Option<String>,
    pub ms: f64,
}

/// Readable summary of a request: "FC03 @0 ×2", "FC06 @5 = 1234".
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
    /// Receives every exchange (log). `None`: nothing is recorded.
    pub sink: Option<Box<dyn Fn(Exchange) + Send>>,
    /// Address numbering seen by the user: 0 = wire address (default),
    /// 1 = "manual" numbering where the first register is number 1 (wire address = address - 1).
    pub address_base: u16,
}

impl Client {
    pub fn new(transport: Box<dyn Transport>, unit: u8) -> Self {
        Self { transport, unit, sink: None, address_base: 0 }
    }

    /// Writes are broadcast: no confirmation and no read-back are possible.
    pub fn is_broadcast(&self) -> bool {
        self.transport.broadcasts(self.unit)
    }

    /// Converts a user address into a wire address.
    fn wire(&self, addr: u16) -> Result<u16> {
        addr.checked_sub(self.address_base)
            .ok_or_else(|| Error::Protocol(format!("{} {addr} {} {}", crate::prefs::tr("adresse", "address"), crate::prefs::tr("invalide : la numérotation commence à", "invalid: numbering starts at"), self.address_base)))
    }

    /// Sends a PDU and returns the response, turning exceptions into errors.
    pub fn call(&mut self, pdu: &[u8]) -> Result<Vec<u8>> {
        let at = std::time::SystemTime::now();
        let t0 = std::time::Instant::now();
        let resp = self.transport.request(self.unit, pdu);
        let (raw, result) = match resp {
            Ok(r) => {
                let v = Self::validate(pdu, &r);
                // after a broadcast nothing was received: do not log an answer
                ((!self.transport.broadcasts(self.unit)).then(|| r.clone()), v.map(|_| r))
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
        // Writes: the device confirms by echoing the request (FC05 / FC06) or its address
        // and quantity (FC16). Anything else means the write may not be the one we sent.
        let echo = match pdu[0] {
            FC_WRITE_COIL | FC_WRITE_REG => Some(pdu),
            FC_WRITE_REGS => pdu.get(..5),
            _ => None,
        };
        if let Some(echo) = echo {
            if resp != echo {
                return Err(Error::Protocol(format!(
                    "{} {} ({} {})",
                    crate::prefs::tr("confirmation d'écriture incohérente :", "inconsistent write confirmation:"),
                    hex(resp),
                    crate::prefs::tr("attendu", "expected"),
                    hex(echo)
                )));
            }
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

    /// FC 16: writes several consecutive registers (1 to 123, the Modbus limit).
    pub fn write_multiple_regs(&mut self, addr: u16, values: &[u16]) -> Result<()> {
        if values.is_empty() || values.len() > 123 {
            return Err(Error::Protocol(format!("{} {}", crate::prefs::tr("FC16 : 1 à 123 registres par écriture, demandé :", "FC16: 1 to 123 registers per write, requested:"), values.len())));
        }
        let addr = self.wire(addr)?;
        let mut pdu = vec![FC_WRITE_REGS, (addr >> 8) as u8, addr as u8, (values.len() >> 8) as u8, values.len() as u8, (values.len() * 2) as u8];
        pdu.extend(values.iter().flat_map(|v| v.to_be_bytes()));
        self.call(&pdu).map(|_| ())
    }

    /// FC 0x2B / MEI 0x0E: device identification ("basic" level).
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    /// Transport that replays canned answers and records what was sent.
    #[derive(Clone, Default)]
    struct Script {
        answers: Arc<Mutex<VecDeque<Result<Vec<u8>>>>>,
        sent: Arc<Mutex<Vec<(u8, Vec<u8>)>>>,
    }
    impl Transport for Script {
        fn request(&mut self, unit: u8, pdu: &[u8]) -> Result<Vec<u8>> {
            self.sent.lock().unwrap().push((unit, pdu.to_vec()));
            self.answers.lock().unwrap().pop_front().unwrap_or(Err(Error::Timeout))
        }
    }

    fn client(answers: Vec<Result<Vec<u8>>>) -> (Client, Script) {
        let s = Script::default();
        s.answers.lock().unwrap().extend(answers);
        (Client::new(Box::new(s.clone()), 1), s)
    }

    fn sent(s: &Script) -> Vec<Vec<u8>> {
        s.sent.lock().unwrap().iter().map(|(_, p)| p.clone()).collect()
    }

    #[test]
    fn crc_known_vectors() {
        // Check value of the CRC-16/MODBUS catalogue entry
        assert_eq!(crc16(b"123456789"), 0x4B37);
        assert_eq!(crc16(&[]), 0xFFFF);
        // Classic frames: the CRC is sent low byte first
        let wire = |f: &[u8]| crc16(f).to_le_bytes();
        assert_eq!(wire(&[0x01, 0x03, 0x00, 0x00, 0x00, 0x0A]), [0xC5, 0xCD]);
        assert_eq!(wire(&[0x11, 0x03, 0x00, 0x6B, 0x00, 0x03]), [0x76, 0x87]);
        assert_eq!(wire(&[0x01, 0x06, 0x00, 0x01, 0x00, 0x03]), [0x98, 0x0B]);
        // A frame followed by its CRC gives 0
        let mut f = vec![0x11, 0x03, 0x00, 0x6B, 0x00, 0x03];
        f.extend(crc16(&f).to_le_bytes());
        assert_eq!(crc16(&f), 0);
    }

    #[test]
    fn read_regs_frame_and_decode() {
        let (mut c, s) = client(vec![Ok(vec![3, 4, 0x12, 0x34, 0xAB, 0xCD])]);
        c.unit = 17;
        assert_eq!(c.read_regs(FC_READ_HOLDING, 0x006B, 2).unwrap(), vec![0x1234, 0xABCD]);
        assert_eq!(s.sent.lock().unwrap()[0], (17, vec![3, 0x00, 0x6B, 0x00, 0x02]));
    }

    #[test]
    fn read_regs_rejects_bad_lengths() {
        for bad in [vec![3], vec![3, 4, 0, 1], vec![3, 2, 0, 1, 0, 2], vec![3, 4, 0, 1, 0, 2, 9]] {
            let (mut c, _) = client(vec![Ok(bad.clone())]);
            assert!(matches!(c.read_regs(FC_READ_HOLDING, 0, 2), Err(Error::Protocol(_))), "{bad:?}");
        }
    }

    #[test]
    fn read_bits_lsb_first() {
        // 10 coils: 0xCD = 1100_1101, 0x01 → bits 0,2,3,6,7 then 8
        let (mut c, s) = client(vec![Ok(vec![1, 2, 0xCD, 0x01])]);
        let b = c.read_bits(FC_READ_COILS, 19, 10).unwrap();
        let on: Vec<usize> = b.iter().enumerate().filter(|(_, x)| **x).map(|(i, _)| i).collect();
        assert_eq!(on, vec![0, 2, 3, 6, 7, 8]);
        assert_eq!(sent(&s)[0], vec![1, 0, 19, 0, 10]);
        // byte count must match the quantity
        let (mut c, _) = client(vec![Ok(vec![1, 1, 0xCD])]);
        assert!(c.read_bits(FC_READ_COILS, 0, 10).is_err());
    }

    #[test]
    fn exceptions_and_wrong_function() {
        let (mut c, _) = client(vec![Ok(vec![0x83, 0x02]), Ok(vec![0x83]), Ok(vec![4, 2, 0, 0]), Ok(vec![])]);
        assert!(matches!(c.read_regs(FC_READ_HOLDING, 0, 1), Err(Error::Exception(2))));
        // truncated exception: code 0, not a panic
        assert!(matches!(c.read_regs(FC_READ_HOLDING, 0, 1), Err(Error::Exception(0))));
        assert!(matches!(c.read_regs(FC_READ_HOLDING, 0, 1), Err(Error::Protocol(_))));
        assert!(matches!(c.read_regs(FC_READ_HOLDING, 0, 1), Err(Error::Protocol(_))));
        assert!(exception_name(0x02).contains("ad") && exception_name(0x7F) != exception_name(0x01));
    }

    #[test]
    fn write_frames() {
        let (mut c, s) = client(vec![
            Ok(vec![5, 0, 0xAC, 0xFF, 0x00]),
            Ok(vec![5, 0, 0xAC, 0x00, 0x00]),
            Ok(vec![6, 0, 1, 0, 3]),
            Ok(vec![0x10, 0, 1, 0, 2]),
        ]);
        c.write_single_coil(0xAC, true).unwrap();
        c.write_single_coil(0xAC, false).unwrap();
        c.write_single_reg(1, 3).unwrap();
        c.write_multiple_regs(1, &[0x000A, 0x0102]).unwrap();
        assert_eq!(sent(&s), vec![
            vec![5, 0, 0xAC, 0xFF, 0x00],
            vec![5, 0, 0xAC, 0x00, 0x00],
            vec![6, 0, 1, 0, 3],
            vec![0x10, 0, 1, 0, 2, 4, 0x00, 0x0A, 0x01, 0x02],
        ]);
    }

    #[test]
    fn write_confirmation_must_echo_the_request() {
        // FC06: the device answers another value
        let (mut c, _) = client(vec![Ok(vec![6, 0, 1, 0, 4])]);
        assert!(matches!(c.write_single_reg(1, 3), Err(Error::Protocol(_))));
        // FC05: truncated echo
        let (mut c, _) = client(vec![Ok(vec![5, 0, 1])]);
        assert!(matches!(c.write_single_coil(1, true), Err(Error::Protocol(_))));
        // FC16: wrong quantity confirmed
        let (mut c, _) = client(vec![Ok(vec![0x10, 0, 1, 0, 1])]);
        assert!(matches!(c.write_multiple_regs(1, &[1, 2]), Err(Error::Protocol(_))));
        // FC16: echo of the full request (some devices do it) is not the spec answer
        let (mut c, _) = client(vec![Ok(vec![0x10, 0, 1, 0, 1, 2, 0, 7])]);
        assert!(c.write_multiple_regs(1, &[7]).is_err());
        // an exception stays an exception
        let (mut c, _) = client(vec![Ok(vec![0x86, 0x02])]);
        assert!(matches!(c.write_single_reg(1, 3), Err(Error::Exception(2))));
    }

    #[test]
    fn write_multiple_limits() {
        let (mut c, s) = client(vec![]);
        assert!(c.write_multiple_regs(0, &[]).is_err());
        assert!(c.write_multiple_regs(0, &[0; 124]).is_err());
        assert!(sent(&s).is_empty(), "nothing must be sent");
        let (mut c, s) = client(vec![Ok(vec![0x10, 0, 0, 0, 123])]);
        c.write_multiple_regs(0, &[0; 123]).unwrap();
        assert_eq!(sent(&s)[0][5], 246);
    }

    #[test]
    fn address_base_one() {
        let (mut c, s) = client(vec![Ok(vec![3, 2, 0, 9]), Ok(vec![6, 0, 9, 0, 1])]);
        c.address_base = 1;
        assert!(c.read_regs(FC_READ_HOLDING, 0, 1).is_err());
        c.read_regs(FC_READ_HOLDING, 1, 1).unwrap();
        c.write_single_reg(10, 1).unwrap();
        assert_eq!(sent(&s), vec![vec![3, 0, 0, 0, 1], vec![6, 0, 9, 0, 1]]);
    }

    #[test]
    fn device_id_multi_part() {
        let part1 = vec![0x2B, 0x0E, 0x01, 0x01, 0xFF, 0x01, 0x01, 0x00, 0x03, b'A', b'C', b'M'];
        let part2 = vec![0x2B, 0x0E, 0x01, 0x01, 0x00, 0x00, 0x02, 0x01, 0x02, b'X', b'1', 0x02, 0x03, b'1', b'.', b'0'];
        let (mut c, s) = client(vec![Ok(part1), Ok(part2)]);
        let ids = c.read_device_id().unwrap();
        let got: Vec<_> = ids.iter().map(|o| (o.id, o.name.as_str(), o.value.as_str())).collect();
        assert_eq!(got, vec![(0, "VendorName", "ACM"), (1, "ProductCode", "X1"), (2, "MajorMinorRevision", "1.0")]);
        // the second request starts at the object announced by "next object id"
        assert_eq!(sent(&s), vec![vec![0x2B, 0x0E, 0x01, 0x00], vec![0x2B, 0x0E, 0x01, 0x01]]);
    }

    #[test]
    fn device_id_truncated_is_an_error() {
        for bad in [
            vec![0x2B, 0x0E, 0x01, 0x01, 0x00, 0x00],                         // header too short
            vec![0x2B, 0x0E, 0x01, 0x01, 0x00, 0x00, 0x01, 0x00],             // object header cut
            vec![0x2B, 0x0E, 0x01, 0x01, 0x00, 0x00, 0x01, 0x00, 0x05, b'A'], // value cut
            vec![0x2B, 0x0D, 0x01, 0x01, 0x00, 0x00, 0x00],                   // wrong MEI type
        ] {
            let (mut c, _) = client(vec![Ok(bad.clone())]);
            assert!(matches!(c.read_device_id(), Err(Error::Protocol(_))), "{bad:?}");
        }
    }

    #[test]
    fn device_id_stops_after_16_parts() {
        // a device that always says "more follows" must not loop forever
        let part = vec![0x2B, 0x0E, 0x01, 0x01, 0xFF, 0x00, 0x00];
        let (mut c, s) = client((0..20).map(|_| Ok(part.clone())).collect());
        c.read_device_id().unwrap();
        assert_eq!(sent(&s).len(), 16);
    }

    #[test]
    fn sink_records_every_exchange() {
        let (mut c, _) = client(vec![Ok(vec![3, 2, 0, 1]), Ok(vec![0x83, 0x02])]);
        let log = Arc::new(Mutex::new(Vec::new()));
        let l = log.clone();
        c.sink = Some(Box::new(move |e| l.lock().unwrap().push(e)));
        c.read_regs(FC_READ_HOLDING, 0, 1).unwrap();
        let _ = c.read_regs(FC_READ_HOLDING, 0, 1);
        let _ = c.read_regs(FC_READ_HOLDING, 0, 1); // no answer left: timeout
        let log = log.lock().unwrap();
        assert_eq!(log.len(), 3);
        assert!(log[0].error.is_none() && log[0].response.is_some());
        assert!(log[1].error.is_some() && log[1].response == Some(vec![0x83, 0x02]));
        assert!(log[2].error.is_some() && log[2].response.is_none());
    }

    #[test]
    fn io_errors() {
        assert!(matches!(Error::from(io::Error::from(io::ErrorKind::TimedOut)), Error::Timeout));
        assert!(matches!(Error::from(io::Error::from(io::ErrorKind::WouldBlock)), Error::Timeout));
        assert!(matches!(Error::from(io::Error::from(io::ErrorKind::ConnectionReset)), Error::Io(_)));
    }

    #[test]
    fn describe() {
        assert_eq!(describe_request(&[3, 0, 10, 0, 2]), "FC03 @10 ×2");
        assert_eq!(describe_request(&[6, 0, 5, 0x04, 0xD2]), "✎ FC06 @5 = 1234");
        assert_eq!(describe_request(&[0x10, 0, 1, 0, 2, 4, 0, 0, 0, 0]), "✎ FC16 @1 ×2");
        assert_eq!(describe_request(&[0x2B, 0x0E]), "FC2B");
        assert_eq!(describe_request(&[3, 0]), "FC03");
        assert_eq!(describe_request(&[]), "");
    }
}
