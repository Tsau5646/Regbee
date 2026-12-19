//! Transports : Modbus TCP, RTU sur série, RTU encapsulé dans TCP.

use crate::protocol::{crc16, Client, Error, Result, Transport};
use clap::ValueEnum;
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize, Deserialize)]
pub enum Framing {
    /// Modbus TCP standard (en-tête MBAP)
    Tcp,
    /// Trames RTU (avec CRC) transportées dans un flux TCP
    RtuOverTcp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ParityArg {
    None,
    Even,
    Odd,
}

impl ParityArg {
    pub fn label(self) -> &'static str {
        match self {
            ParityArg::None => "N",
            ParityArg::Even => "E",
            ParityArg::Odd => "O",
        }
    }
}

pub fn normalize_addr(s: &str, default_port: u16) -> String {
    if s.contains(':') {
        s.to_string()
    } else {
        format!("{s}:{default_port}")
    }
}

pub fn tcp_connect(addr: SocketAddr, timeout: Duration) -> Result<TcpStream> {
    let s = TcpStream::connect_timeout(&addr, timeout)?;
    s.set_read_timeout(Some(timeout))?;
    s.set_write_timeout(Some(timeout))?;
    let _ = s.set_nodelay(true);
    Ok(s)
}

pub fn resolve(addr: &str) -> Result<SocketAddr> {
    addr.to_socket_addrs()?
        .next()
        .ok_or_else(|| Error::Protocol(format!("adresse introuvable : {addr}")))
}

pub fn open_tcp_client(addr: SocketAddr, framing: Framing, unit: u8, timeout: Duration) -> Result<Client> {
    let link = TcpLink::connect(addr, timeout)?;
    let t: Box<dyn Transport> = match framing {
        Framing::Tcp => Box::new(TcpTransport { link, tid: 0 }),
        Framing::RtuOverTcp => Box::new(RtuTransport { io: RtuIo::Tcp(link) }),
    };
    Ok(Client::new(t, unit))
}

/// Connexion TCP qui se rouvre d'elle-même après une erreur.
///
/// Après un délai dépassé ou une trame illisible, des octets en retard (la réponse tardive de
/// l'appareil, la fin d'une trame tronquée…) peuvent encore arriver sur la socket : les lire comme
/// réponse à la requête suivante décalerait toutes les lectures. On abandonne donc la socket et on
/// en ouvre une neuve à la requête suivante ; les octets en retard partent avec l'ancienne.
pub struct TcpLink {
    addr: SocketAddr,
    timeout: Duration,
    stream: Option<TcpStream>,
}

impl TcpLink {
    pub fn connect(addr: SocketAddr, timeout: Duration) -> Result<Self> {
        Ok(Self { addr, timeout, stream: Some(tcp_connect(addr, timeout)?) })
    }

    /// Exécute un échange ; en cas d'erreur, la socket est abandonnée (reconnexion au prochain appel).
    fn exchange<T>(&mut self, f: impl FnOnce(&mut TcpStream) -> Result<T>) -> Result<T> {
        if self.stream.is_none() {
            self.stream = Some(tcp_connect(self.addr, self.timeout)?);
        }
        let r = f(self.stream.as_mut().expect("socket ouverte juste au-dessus"));
        if r.is_err() {
            self.stream = None;
        }
        r
    }
}

pub fn open_serial_client(
    path: &str,
    baud: u32,
    parity: ParityArg,
    stop_bits: u8,
    unit: u8,
    timeout: Duration,
) -> Result<Client> {
    let p = serialport::new(path, baud)
        .data_bits(serialport::DataBits::Eight)
        .parity(match parity {
            ParityArg::None => serialport::Parity::None,
            ParityArg::Even => serialport::Parity::Even,
            ParityArg::Odd => serialport::Parity::Odd,
        })
        .stop_bits(if stop_bits == 2 { serialport::StopBits::Two } else { serialport::StopBits::One })
        .timeout(timeout)
        .open()
        .map_err(|e| Error::Protocol(format!("ouverture de {path} impossible : {e}")))?;
    Ok(Client::new(Box::new(RtuTransport { io: RtuIo::Serial(p) }), unit))
}

// ---------------------------------------------------------------- Modbus TCP

pub struct TcpTransport {
    link: TcpLink,
    tid: u16,
}

/// Réponses d'autres transactions (en retard) que l'on accepte d'écarter avant d'abandonner.
const MAX_STALE_FRAMES: usize = 16;

fn tcp_exchange(stream: &mut TcpStream, tid: u16, frame: &[u8]) -> Result<Vec<u8>> {
    stream.write_all(frame)?;
    for _ in 0..=MAX_STALE_FRAMES {
        let mut hdr = [0u8; 7];
        stream.read_exact(&mut hdr)?;
        let rtid = u16::from_be_bytes([hdr[0], hdr[1]]);
        let proto = u16::from_be_bytes([hdr[2], hdr[3]]);
        let rlen = u16::from_be_bytes([hdr[4], hdr[5]]) as usize;
        if proto != 0 || !(2..=254).contains(&rlen) {
            return Err(Error::Protocol("en-tête MBAP invalide".into()));
        }
        // Le corps est toujours lu, même pour une réponse à écarter : le flux reste aligné sur les trames.
        let mut body = vec![0u8; rlen - 1];
        stream.read_exact(&mut body)?;
        if rtid == tid {
            return Ok(body);
        }
        // Réponse tardive à une requête précédente : on l'écarte et on attend la nôtre.
    }
    Err(Error::Protocol("identifiant de transaction inattendu".into()))
}

impl Transport for TcpTransport {
    fn request(&mut self, unit: u8, pdu: &[u8]) -> Result<Vec<u8>> {
        self.tid = self.tid.wrapping_add(1);
        let tid = self.tid;
        let len = (pdu.len() + 1) as u16;
        let mut frame = Vec::with_capacity(7 + pdu.len());
        frame.extend_from_slice(&tid.to_be_bytes());
        frame.extend_from_slice(&[0, 0]);
        frame.extend_from_slice(&len.to_be_bytes());
        frame.push(unit);
        frame.extend_from_slice(pdu);
        self.link.exchange(|s| tcp_exchange(s, tid, &frame))
    }
}

// ------------------------------------------------------------------------ RTU

pub enum RtuIo {
    Tcp(TcpLink),
    Serial(Box<dyn serialport::SerialPort>),
}

pub struct RtuTransport {
    io: RtuIo,
}

fn read_until_len(io: &mut impl Read, buf: &mut Vec<u8>, n: usize) -> Result<()> {
    let mut b = [0u8; 1];
    while buf.len() < n {
        match io.read(&mut b) {
            Ok(0) => return Err(Error::Protocol("connexion fermée".into())),
            Ok(_) => buf.push(b[0]),
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

/// Lit une trame RTU complète (adresse + PDU + CRC) et en vérifie le CRC.
pub fn read_rtu_frame(io: &mut impl Read) -> Result<Vec<u8>> {
    let mut buf = Vec::new();
    read_until_len(io, &mut buf, 2)?;
    let func = buf[1];
    let total = if func & 0x80 != 0 {
        5
    } else {
        match func {
            1..=4 => {
                read_until_len(io, &mut buf, 3)?;
                3 + buf[2] as usize + 2
            }
            5 | 6 | 15 | 16 => 8,
            _ => 0,
        }
    };
    if total > 0 {
        read_until_len(io, &mut buf, total)?;
    } else {
        // Longueur inconnue : on s'arrête dès que le CRC est valide.
        loop {
            let n = buf.len() + 1;
            read_until_len(io, &mut buf, n)?;
            if buf.len() >= 5 && crc_ok(&buf) {
                break;
            }
            if buf.len() > 256 {
                return Err(Error::Protocol("trame RTU trop longue".into()));
            }
        }
    }
    if !crc_ok(&buf) {
        return Err(Error::Protocol("CRC invalide".into()));
    }
    Ok(buf)
}

pub fn crc_ok(frame: &[u8]) -> bool {
    let n = frame.len();
    n >= 4 && crc16(&frame[..n - 2]).to_le_bytes() == [frame[n - 2], frame[n - 1]]
}

/// Envoie une trame RTU et lit la réponse (PDU sans adresse ni CRC).
fn rtu_exchange(io: &mut (impl Read + Write), unit: u8, pdu: &[u8]) -> Result<Vec<u8>> {
    let mut frame = Vec::with_capacity(pdu.len() + 3);
    frame.push(unit);
    frame.extend_from_slice(pdu);
    frame.extend_from_slice(&crc16(&frame).to_le_bytes());
    io.write_all(&frame)?;
    io.flush()?;

    let resp = read_rtu_frame(io)?;
    if resp[0] != unit {
        return Err(Error::Protocol(format!("réponse de l'esclave {} (attendu {unit})", resp[0])));
    }
    Ok(resp[1..resp.len() - 2].to_vec())
}

impl Transport for RtuTransport {
    fn request(&mut self, unit: u8, pdu: &[u8]) -> Result<Vec<u8>> {
        match &mut self.io {
            RtuIo::Serial(s) => {
                // Octets en retard (réponse tardive, bruit) : on les jette avant d'envoyer.
                let _ = s.clear(serialport::ClearBuffer::Input);
                rtu_exchange(s, unit, pdu)
            }
            // Sans identifiant de transaction, une réponse tardive serait prise pour la suivante :
            // la connexion est rouverte après toute erreur (voir `TcpLink`).
            RtuIo::Tcp(link) => link.exchange(|s| rtu_exchange(s, unit, pdu)),
        }
    }
}
