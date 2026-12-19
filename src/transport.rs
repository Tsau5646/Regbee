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
    let stream = tcp_connect(addr, timeout)?;
    let t: Box<dyn Transport> = match framing {
        Framing::Tcp => Box::new(TcpTransport { stream, tid: 0 }),
        Framing::RtuOverTcp => Box::new(RtuTransport { io: RtuIo::Tcp(stream) }),
    };
    Ok(Client::new(t, unit))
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
    stream: TcpStream,
    tid: u16,
}

impl Transport for TcpTransport {
    fn request(&mut self, unit: u8, pdu: &[u8]) -> Result<Vec<u8>> {
        self.tid = self.tid.wrapping_add(1);
        let len = (pdu.len() + 1) as u16;
        let mut frame = Vec::with_capacity(7 + pdu.len());
        frame.extend_from_slice(&self.tid.to_be_bytes());
        frame.extend_from_slice(&[0, 0]);
        frame.extend_from_slice(&len.to_be_bytes());
        frame.push(unit);
        frame.extend_from_slice(pdu);
        self.stream.write_all(&frame)?;

        let mut hdr = [0u8; 7];
        self.stream.read_exact(&mut hdr)?;
        let rtid = u16::from_be_bytes([hdr[0], hdr[1]]);
        let proto = u16::from_be_bytes([hdr[2], hdr[3]]);
        let rlen = u16::from_be_bytes([hdr[4], hdr[5]]) as usize;
        if proto != 0 || !(2..=254).contains(&rlen) {
            return Err(Error::Protocol("en-tête MBAP invalide".into()));
        }
        if rtid != self.tid {
            return Err(Error::Protocol("identifiant de transaction inattendu".into()));
        }
        let mut body = vec![0u8; rlen - 1];
        self.stream.read_exact(&mut body)?;
        Ok(body)
    }
}

// ------------------------------------------------------------------------ RTU

pub enum RtuIo {
    Tcp(TcpStream),
    Serial(Box<dyn serialport::SerialPort>),
}

impl Read for RtuIo {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            RtuIo::Tcp(s) => s.read(buf),
            RtuIo::Serial(s) => s.read(buf),
        }
    }
}

impl Write for RtuIo {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            RtuIo::Tcp(s) => s.write(buf),
            RtuIo::Serial(s) => s.write(buf),
        }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            RtuIo::Tcp(s) => s.flush(),
            RtuIo::Serial(s) => s.flush(),
        }
    }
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

impl Transport for RtuTransport {
    fn request(&mut self, unit: u8, pdu: &[u8]) -> Result<Vec<u8>> {
        if let RtuIo::Serial(s) = &mut self.io {
            let _ = s.clear(serialport::ClearBuffer::Input);
        }
        let mut frame = Vec::with_capacity(pdu.len() + 3);
        frame.push(unit);
        frame.extend_from_slice(pdu);
        frame.extend_from_slice(&crc16(&frame).to_le_bytes());
        self.io.write_all(&frame)?;
        self.io.flush()?;

        let resp = read_rtu_frame(&mut self.io)?;
        if resp[0] != unit {
            return Err(Error::Protocol(format!("réponse de l'esclave {} (attendu {unit})", resp[0])));
        }
        Ok(resp[1..resp.len() - 2].to_vec())
    }
}
