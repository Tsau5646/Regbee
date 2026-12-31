//! Transports: Modbus TCP, RTU over serial, RTU encapsulated in TCP.

use crate::prefs::{colon, tr};
use crate::protocol::{crc16, Client, Error, Result, Transport};
use clap::ValueEnum;
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize, Deserialize)]
pub enum Framing {
    /// Standard Modbus TCP (MBAP header)
    Tcp,
    /// RTU frames (with CRC) carried over a TCP stream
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
    let s = TcpStream::connect_timeout(&addr, timeout).map_err(connect_error)?;
    s.set_read_timeout(Some(timeout))?;
    s.set_write_timeout(Some(timeout))?;
    let _ = s.set_nodelay(true);
    Ok(s)
}

/// macOS 15+ blocks an app's local network access until the user allows it; the refusal
/// shows up as "No route to host".
fn connect_error(e: std::io::Error) -> Error {
    #[cfg(target_os = "macos")]
    if e.raw_os_error() == Some(65) {
        let hint = tr(
            "si macOS l'a demandé, autorise Regbee dans Réglages Système › Confidentialité et sécurité › Réseau local",
            "if macOS asked, allow Regbee in System Settings › Privacy & Security › Local Network",
        );
        return Error::Io(std::io::Error::new(e.kind(), format!("{e} — {hint}")));
    }
    e.into()
}

pub fn resolve(addr: &str) -> Result<SocketAddr> {
    addr.to_socket_addrs()?
        .next()
        .ok_or_else(|| Error::Protocol(format!("{} {addr}", tr("adresse introuvable :", "address not found:"))))
}

pub fn open_tcp_client(addr: SocketAddr, framing: Framing, unit: u8, timeout: Duration) -> Result<Client> {
    let link = TcpLink::connect(addr, timeout)?;
    let t: Box<dyn Transport> = match framing {
        Framing::Tcp => Box::new(TcpTransport { link, tid: 0 }),
        Framing::RtuOverTcp => Box::new(RtuTransport { io: RtuIo::Tcp(link) }),
    };
    Ok(Client::new(t, unit))
}

/// TCP connection that reopens itself after an error.
///
/// After a timeout or an unreadable frame, late bytes (the device's late answer, the end of a
/// truncated frame…) may still arrive on the socket: reading them as the answer to the next
/// request would shift every read. So the socket is dropped and a new one is opened on the next
/// request; the late bytes go away with the old one.
pub struct TcpLink {
    addr: SocketAddr,
    timeout: Duration,
    stream: Option<TcpStream>,
}

impl TcpLink {
    pub fn connect(addr: SocketAddr, timeout: Duration) -> Result<Self> {
        Ok(Self { addr, timeout, stream: Some(tcp_connect(addr, timeout)?) })
    }

    /// Runs one exchange; on error the socket is dropped (reconnects on the next call).
    fn exchange<T>(&mut self, f: impl FnOnce(&mut TcpStream) -> Result<T>) -> Result<T> {
        if self.stream.is_none() {
            self.stream = Some(tcp_connect(self.addr, self.timeout)?);
        }
        let r = f(self.stream.as_mut().expect("socket opened just above"));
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
    open_serial_client_fmt(path, baud, 8, parity, stop_bits, unit, timeout)
}

/// Like `open_serial_client`, with the number of data bits (7 or 8). Modbus RTU requires 8 bits:
/// 7 bits only exists on non-standard devices (or Modbus ASCII) and is mostly for testing.
pub fn open_serial_client_fmt(
    path: &str,
    baud: u32,
    data_bits: u8,
    parity: ParityArg,
    stop_bits: u8,
    unit: u8,
    timeout: Duration,
) -> Result<Client> {
    let p = serialport::new(path, baud)
        .data_bits(if data_bits == 7 { serialport::DataBits::Seven } else { serialport::DataBits::Eight })
        .parity(match parity {
            ParityArg::None => serialport::Parity::None,
            ParityArg::Even => serialport::Parity::Even,
            ParityArg::Odd => serialport::Parity::Odd,
        })
        .stop_bits(if stop_bits == 2 { serialport::StopBits::Two } else { serialport::StopBits::One })
        .timeout(timeout)
        .open()
        .map_err(|e| Error::Protocol(format!("{} {path}{} {e}", tr("impossible d'ouvrir", "cannot open"), colon())))?;
    // one character = start + data + optional parity + stop bit(s): 8N1 = 10 bits, 8E2 = 12 bits
    let char_bits = 1 + data_bits.clamp(7, 8) as u32 + u32::from(parity != ParityArg::None) + stop_bits.clamp(1, 2) as u32;
    let mut link = SerialLink::new(p, baud, timeout);
    link.silence = rtu_silence_bits(baud, char_bits.max(11));
    Ok(Client::new(Box::new(RtuTransport { io: RtuIo::Serial(link) }), unit))
}

/// RTU client on an already open serial port (also used by tests with a pseudo-terminal pair).
pub fn serial_client_from_port(port: Box<dyn serialport::SerialPort>, baud: u32, unit: u8, timeout: Duration) -> Client {
    Client::new(Box::new(RtuTransport { io: RtuIo::Serial(SerialLink::new(port, baud, timeout)) }), unit)
}

/// Minimum silence between two RTU frames (t3.5 of the Modbus serial spec): 3.5 characters of
/// 11 bits (start + 8 data + parity or 2nd stop + stop), i.e. 38.5 bit times.
/// Above 19200 baud the spec sets 1.75 ms.
pub fn rtu_silence(baud: u32) -> Duration {
    rtu_silence_bits(baud, 11)
}

/// t3.5 for `char_bits`-bit characters (12 for 8E2 / 8O2: non-standard but seen in the field).
pub fn rtu_silence_bits(baud: u32, char_bits: u32) -> Duration {
    if baud == 0 || baud > 19_200 {
        Duration::from_micros(1_750)
    } else {
        Duration::from_micros(3_500_000 * char_bits as u64 / baud as u64)
    }
}

/// RS-485 / RS-232 link that honours the RTU silences.
///
/// - Before each frame the line must have been silent for at least t3.5: a slave that sees
///   two frames too close together reads them as one (bad CRC) and does not answer.
/// - After a failure (timeout, bad CRC, truncated frame) the slave may still be sending a late
///   answer: everything is read and dropped until a real silence, otherwise those bytes would be
///   read as the start of the next answer (shifted reads).
pub struct SerialLink {
    port: Box<dyn serialport::SerialPort>,
    silence: Duration,
    timeout: Duration,
    /// End of the last known activity on the line (frame sent or received).
    last: Option<Instant>,
    /// The last exchange failed: the line may not be free yet.
    dirty: bool,
}

impl SerialLink {
    pub fn new(port: Box<dyn serialport::SerialPort>, baud: u32, timeout: Duration) -> Self {
        Self { port, silence: rtu_silence(baud), timeout, last: None, dirty: false }
    }

    /// Silence required to declare the line free after a failure: a full response timeout
    /// (between t3.5 and 1 s). Any shorter and a slightly late answer slipped through and shifted
    /// the next read; slower after an error, but never wrong.
    /// Limit: an answer arriving even later cannot be told apart.
    fn recovery_quiet(&self) -> Duration {
        self.timeout.clamp(self.silence, Duration::from_secs(1))
    }

    /// Reads and drops until `recovery_quiet` of silence; gives up after 4 times that duration if
    /// the line never goes quiet (another master, constant noise).
    fn drain(&mut self) {
        let quiet = self.recovery_quiet();
        // serial port timeouts are in milliseconds: round up
        let quiet = Duration::from_millis((quiet.as_micros() as u64).div_ceil(1000).max(1));
        if self.port.set_timeout(quiet).is_err() {
            return;
        }
        let start = Instant::now();
        let mut buf = [0u8; 256];
        while start.elapsed() < quiet * 4 {
            match self.port.read(&mut buf) {
                Ok(n) if n > 0 => continue, // more bytes: wait for the end
                _ => break,                 // timeout with nothing received: the line is free
            }
        }
        let _ = self.port.set_timeout(self.timeout);
    }

    /// Waits for the line to be free before sending.
    fn wait_line_free(&mut self) {
        if std::mem::take(&mut self.dirty) {
            self.drain();
        } else if let Some(t) = self.last {
            let e = t.elapsed();
            if e < self.silence {
                std::thread::sleep(self.silence - e);
            }
        }
        // stray bytes already received (noise, echo): drop them before sending
        let _ = self.port.clear(serialport::ClearBuffer::Input);
    }

    fn request(&mut self, unit: u8, pdu: &[u8]) -> Result<Vec<u8>> {
        self.wait_line_free();
        let r = rtu_exchange(&mut self.port, unit, pdu);
        self.last = Some(Instant::now());
        self.dirty = r.is_err();
        r
    }
}

// ---------------------------------------------------------------- Modbus TCP

pub struct TcpTransport {
    link: TcpLink,
    tid: u16,
}

/// Late answers to other transactions that may be dropped before giving up.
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
            return Err(Error::Protocol(tr("en-tête MBAP invalide", "invalid MBAP header").into()));
        }
        // The body is always read, even for an answer to drop, so the stream stays frame-aligned.
        let mut body = vec![0u8; rlen - 1];
        stream.read_exact(&mut body)?;
        if rtid == tid {
            return Ok(body);
        }
        // Late answer to an earlier request: drop it and wait for ours.
    }
    Err(Error::Protocol(tr("identifiant de transaction inattendu", "unexpected transaction id").into()))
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
    Serial(SerialLink),
}

pub struct RtuTransport {
    io: RtuIo,
}

fn read_until_len(io: &mut impl Read, buf: &mut Vec<u8>, n: usize) -> Result<()> {
    let mut b = [0u8; 1];
    while buf.len() < n {
        match io.read(&mut b) {
            Ok(0) => return Err(Error::Protocol(tr("connexion fermée", "connection closed").into())),
            Ok(_) => buf.push(b[0]),
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

/// Reads a complete RTU frame (address + PDU + CRC) and checks its CRC.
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
        // Unknown length: stop as soon as the CRC is valid.
        loop {
            let n = buf.len() + 1;
            read_until_len(io, &mut buf, n)?;
            if buf.len() >= 5 && crc_ok(&buf) {
                break;
            }
            if buf.len() > 256 {
                return Err(Error::Protocol(tr("trame RTU trop longue", "RTU frame too long").into()));
            }
        }
    }
    if !crc_ok(&buf) {
        return Err(Error::Protocol(tr("CRC invalide", "invalid CRC").into()));
    }
    Ok(buf)
}

pub fn crc_ok(frame: &[u8]) -> bool {
    let n = frame.len();
    n >= 4 && crc16(&frame[..n - 2]).to_le_bytes() == [frame[n - 2], frame[n - 1]]
}

/// Sends an RTU frame and reads the answer (PDU without address or CRC).
/// Pause after a broadcast, the time for every slave to process it (the serial line spec gives
/// 100 to 200 ms).
const TURNAROUND: Duration = Duration::from_millis(200);

/// Sends a frame. A request to address 0 is a broadcast: only writes make sense, no slave
/// answers, and the response returned is the one a single slave would have echoed.
fn rtu_exchange(io: &mut (impl Read + Write), unit: u8, pdu: &[u8]) -> Result<Vec<u8>> {
    if unit == 0 && !matches!(pdu.first(), Some(5 | 6 | 15 | 16)) {
        return Err(Error::Protocol(tr("adresse 0 = diffusion : seules les écritures sont possibles, aucun esclave ne répond à une lecture", "address 0 = broadcast: only writes are possible, no slave answers a read").into()));
    }
    let mut frame = Vec::with_capacity(pdu.len() + 3);
    frame.push(unit);
    frame.extend_from_slice(pdu);
    frame.extend_from_slice(&crc16(&frame).to_le_bytes());
    io.write_all(&frame)?;
    io.flush()?;
    if unit == 0 {
        std::thread::sleep(TURNAROUND);
        return Ok(pdu[..pdu.len().min(5)].to_vec());
    }

    let resp = read_rtu_frame(io)?;
    if resp[0] != unit {
        return Err(Error::Protocol(format!("{} {} ({} {unit})", tr("réponse de l'esclave", "answer from slave"), resp[0], tr("attendu", "expected"))));
    }
    Ok(resp[1..resp.len() - 2].to_vec())
}

impl Transport for RtuTransport {
    fn request(&mut self, unit: u8, pdu: &[u8]) -> Result<Vec<u8>> {
        match &mut self.io {
            // t3.5 silences and recovery after errors: see `SerialLink`
            RtuIo::Serial(link) => link.request(unit, pdu),
            // Without a transaction id a late answer would be taken for the next one,
            // so the connection is reopened after any error (see `TcpLink`).
            RtuIo::Tcp(link) => {
                let r = link.exchange(|s| rtu_exchange(s, unit, pdu));
                if unit == 0 {
                    // a gateway that answers anyway must not shift the next read
                    link.stream = None;
                }
                r
            }
        }
    }

    fn broadcasts(&self, unit: u8) -> bool {
        unit == 0
    }
}

#[cfg(test)]
mod broadcast_tests {
    use super::*;

    /// Records what is sent; a read means the code waited for an answer.
    #[derive(Default)]
    struct Line(Vec<u8>);
    impl Read for Line {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            panic!("no slave answers a broadcast")
        }
    }
    impl Write for Line {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn broadcast_writes_without_waiting_for_an_answer() {
        let mut line = Line::default();
        let t = Instant::now();
        assert_eq!(rtu_exchange(&mut line, 0, &[6, 0, 10, 0, 42]).unwrap(), vec![6, 0, 10, 0, 42]);
        assert!(t.elapsed() >= TURNAROUND, "slaves need time before the next frame");
        assert_eq!(line.0[..6], [0, 6, 0, 10, 0, 42]);
        // several registers: the echo stops after the quantity
        assert_eq!(rtu_exchange(&mut line, 0, &[16, 0, 1, 0, 1, 2, 0, 7]).unwrap(), vec![16, 0, 1, 0, 1]);
        // reads are refused before anything is sent
        let sent = line.0.len();
        assert!(rtu_exchange(&mut line, 0, &[3, 0, 0, 0, 1]).is_err());
        assert_eq!(line.0.len(), sent);
    }
}
