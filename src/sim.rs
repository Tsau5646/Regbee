//! Small simulated Modbus device (TCP or RTU over TCP) for testing without hardware.

use crate::protocol::crc16;
use crate::transport::{crc_ok, Framing};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;

pub struct SimConfig {
    pub bind: String,
    pub unit: u8,
    pub framing: Framing,
}

struct State {
    holding: BTreeMap<u16, u16>,
    input: BTreeMap<u16, u16>,
    coils: BTreeMap<u16, bool>,
    discrete: BTreeMap<u16, bool>,
}

fn initial_state() -> State {
    let mut s = State { holding: BTreeMap::new(), input: BTreeMap::new(), coils: BTreeMap::new(), discrete: BTreeMap::new() };
    for a in (0..50).chain(200..210) {
        s.holding.insert(a, a * 10);
    }
    for a in 100..120 {
        s.input.insert(a, 1000 + a);
    }
    for a in 0..32 {
        s.coils.insert(a, a % 3 == 0);
    }
    for a in 0..16 {
        s.discrete.insert(a, a % 2 == 0);
    }
    s
}

fn exc(fc: u8, code: u8) -> Vec<u8> {
    vec![fc | 0x80, code]
}

fn handle(st: &Mutex<State>, pdu: &[u8]) -> Vec<u8> {
    let Some(&fc) = pdu.first() else {
        return exc(0, 1);
    };
    let mut st = st.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let word = |i: usize| u16::from_be_bytes([pdu[i], pdu[i + 1]]);
    match fc {
        1..=4 if pdu.len() == 5 => {
            let (addr, qty) = (word(1), word(3));
            let max = if fc <= 2 { 2000 } else { 125 };
            if qty == 0 || qty > max {
                return exc(fc, 3);
            }
            let addrs = (0..qty as u32).map(|i| addr as u32 + i);
            if fc <= 2 {
                let map = if fc == 1 { &st.coils } else { &st.discrete };
                let mut bits = Vec::new();
                for a in addrs {
                    match u16::try_from(a).ok().and_then(|a| map.get(&a)) {
                        Some(&b) => bits.push(b),
                        None => return exc(fc, 2),
                    }
                }
                let mut out = vec![fc, ((qty as usize + 7) / 8) as u8];
                let mut bytes = vec![0u8; (qty as usize + 7) / 8];
                for (i, b) in bits.iter().enumerate() {
                    if *b {
                        bytes[i / 8] |= 1 << (i % 8);
                    }
                }
                out.extend(bytes);
                out
            } else {
                let map = if fc == 3 { &st.holding } else { &st.input };
                let mut out = vec![fc, (qty * 2) as u8];
                for a in addrs {
                    match u16::try_from(a).ok().and_then(|a| map.get(&a)) {
                        Some(v) => out.extend(v.to_be_bytes()),
                        None => return exc(fc, 2),
                    }
                }
                out
            }
        }
        // FC05: only 0xFF00 (on) and 0x0000 (off) are valid
        5 if pdu.len() == 5 && !matches!(word(3), 0xFF00 | 0x0000) => exc(fc, 3),
        5 if pdu.len() == 5 => match st.coils.get_mut(&word(1)) {
            Some(c) => {
                *c = word(3) == 0xFF00;
                pdu.to_vec()
            }
            None => exc(fc, 2),
        },
        6 if pdu.len() == 5 => match st.holding.get_mut(&word(1)) {
            Some(r) => {
                *r = word(3);
                pdu.to_vec()
            }
            None => exc(fc, 2),
        },
        0x10 if pdu.len() >= 6 => {
            let (addr, qty) = (word(1), word(3) as usize);
            if qty == 0 || qty > 123 || pdu[5] as usize != qty * 2 || pdu.len() != 6 + qty * 2 {
                return exc(fc, 3);
            }
            // addresses past 0xFFFF do not exist (no wrap-around)
            let target = |i: usize| addr.checked_add(i as u16);
            if (0..qty).any(|i| target(i).is_none_or(|a| !st.holding.contains_key(&a))) {
                return exc(fc, 2);
            }
            for i in 0..qty {
                st.holding.insert(addr + i as u16, u16::from_be_bytes([pdu[6 + 2 * i], pdu[7 + 2 * i]]));
            }
            pdu[..5].to_vec()
        }
        0x2B if pdu.len() == 4 && pdu[1] == 0x0E => {
            let objs: [(u8, &str); 3] = [(0, "regbee"), (1, "SIM-001"), (2, "0.1")];
            let mut out = vec![0x2B, 0x0E, 0x01, 0x01, 0x00, 0x00, objs.len() as u8];
            for (id, v) in objs {
                out.extend([id, v.len() as u8]);
                out.extend(v.as_bytes());
            }
            out
        }
        _ => exc(fc, 1),
    }
}

fn serve_tcp(mut s: TcpStream, st: Arc<Mutex<State>>, unit: u8) -> std::io::Result<()> {
    loop {
        let mut hdr = [0u8; 7];
        s.read_exact(&mut hdr)?;
        let len = u16::from_be_bytes([hdr[4], hdr[5]]) as usize;
        if len < 2 {
            return Ok(());
        }
        let mut pdu = vec![0u8; len - 1];
        s.read_exact(&mut pdu)?;
        if hdr[6] != unit {
            continue; // silent, like an absent slave
        }
        let resp = handle(&st, &pdu);
        let mut out = hdr[..4].to_vec();
        out.extend(((resp.len() + 1) as u16).to_be_bytes());
        out.push(unit);
        out.extend(resp);
        s.write_all(&out)?;
    }
}

fn serve_rtu(mut s: TcpStream, st: Arc<Mutex<State>>, unit: u8) -> std::io::Result<()> {
    loop {
        // Request length: FC 1-6 = 8 bytes (address, 5-byte PDU, CRC), 0x2B = 7,
        // FC16 = 9 + byte count (the byte count is the 7th byte).
        let mut buf = Vec::new();
        let mut b = [0u8; 1];
        let mut need = 2usize;
        while buf.len() < need {
            s.read_exact(&mut b)?;
            buf.push(b[0]);
            if buf.len() == 2 {
                need = match buf[1] {
                    1..=6 => 8,
                    0x2B => 7,
                    0x10 => 7,
                    _ => 4,
                };
            } else if buf.len() == 7 && buf[1] == 0x10 {
                need = 9 + buf[6] as usize;
            }
        }
        if !crc_ok(&buf) || buf[0] != unit {
            continue;
        }
        let resp = handle(&st, &buf[1..buf.len() - 2]);
        let mut out = vec![unit];
        out.extend(resp);
        out.extend(crc16(&out).to_le_bytes());
        s.write_all(&out)?;
    }
}

/// Starts the simulator in the background and returns the actual listening address.
pub fn spawn(cfg: SimConfig) -> std::io::Result<SocketAddr> {
    let listener = TcpListener::bind(&cfg.bind)?;
    let addr = listener.local_addr()?;
    let st = Arc::new(Mutex::new(initial_state()));
    thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let st = st.clone();
            let (unit, framing) = (cfg.unit, cfg.framing);
            thread::spawn(move || {
                let _ = match framing {
                    Framing::Tcp => serve_tcp(conn, st, unit),
                    Framing::RtuOverTcp => serve_rtu(conn, st, unit),
                };
            });
        }
    });
    Ok(addr)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sim() -> Mutex<State> {
        Mutex::new(initial_state())
    }

    #[test]
    fn reads() {
        let st = sim();
        assert_eq!(handle(&st, &[3, 0, 5, 0, 2]), vec![3, 4, 0, 50, 0, 60]);
        assert_eq!(handle(&st, &[4, 0, 100, 0, 1]), vec![4, 2, 0x04, 0x4C]); // 1100
        // coils 0..9: true every 3 → 0, 3, 6, 9 → 0b0100_1001, 0b10
        assert_eq!(handle(&st, &[1, 0, 0, 0, 10]), vec![1, 2, 0x49, 0x02]);
        assert_eq!(handle(&st, &[2, 0, 0, 0, 8]), vec![2, 1, 0x55]);
    }

    #[test]
    fn read_exceptions() {
        let st = sim();
        assert_eq!(handle(&st, &[3, 0, 0, 0, 0]), vec![0x83, 3], "quantity 0");
        assert_eq!(handle(&st, &[3, 0, 0, 0, 126]), vec![0x83, 3], "more than 125 registers");
        assert_eq!(handle(&st, &[1, 0, 0, 0x07, 0xD1]), vec![0x81, 3], "more than 2000 bits");
        assert_eq!(handle(&st, &[3, 0, 48, 0, 3]), vec![0x83, 2], "range runs past the last register");
        assert_eq!(handle(&st, &[3, 0xFF, 0xFF, 0, 2]), vec![0x83, 2], "no wrap-around past 0xFFFF");
        assert_eq!(handle(&st, &[0x07]), vec![0x87, 1], "unknown function");
        assert_eq!(handle(&st, &[3, 0, 0]), vec![0x83, 1], "truncated request");
        assert_eq!(handle(&st, &[]), vec![0x80, 1], "empty request");
    }

    #[test]
    fn writes_then_read_back() {
        let st = sim();
        assert_eq!(handle(&st, &[6, 0, 7, 0x12, 0x34]), vec![6, 0, 7, 0x12, 0x34]);
        assert_eq!(handle(&st, &[3, 0, 7, 0, 1]), vec![3, 2, 0x12, 0x34]);
        assert_eq!(handle(&st, &[5, 0, 1, 0xFF, 0]), vec![5, 0, 1, 0xFF, 0]);
        assert_eq!(handle(&st, &[1, 0, 0, 0, 2]), vec![1, 1, 0b11]);
        assert_eq!(handle(&st, &[5, 0, 0, 0, 0]), vec![5, 0, 0, 0, 0]);
        assert_eq!(handle(&st, &[1, 0, 0, 0, 2]), vec![1, 1, 0b10]);
        assert_eq!(handle(&st, &[0x10, 0, 200, 0, 2, 4, 0xAA, 0xBB, 0xCC, 0xDD]), vec![0x10, 0, 200, 0, 2]);
        assert_eq!(handle(&st, &[3, 0, 200, 0, 2]), vec![3, 4, 0xAA, 0xBB, 0xCC, 0xDD]);
    }

    #[test]
    fn write_exceptions() {
        let st = sim();
        assert_eq!(handle(&st, &[5, 0, 1, 0x12, 0x34]), vec![0x85, 3], "FC05 value other than FF00/0000");
        assert_eq!(handle(&st, &[5, 0, 99, 0xFF, 0]), vec![0x85, 2]);
        assert_eq!(handle(&st, &[6, 0, 99, 0, 1]), vec![0x86, 2]);
        assert_eq!(handle(&st, &[0x10, 0, 0, 0, 2, 3, 0, 1, 0]), vec![0x90, 3], "byte count does not match");
        assert_eq!(handle(&st, &[0x10, 0, 0, 0, 0, 0]), vec![0x90, 3], "quantity 0");
        assert_eq!(handle(&st, &[0x10, 0, 49, 0, 2, 4, 0, 1, 0, 2]), vec![0x90, 2], "range runs past the last register");
        assert_eq!(handle(&st, &[0x10, 0xFF, 0xFF, 0, 2, 4, 0, 1, 0, 2]), vec![0x90, 2], "no wrap-around past 0xFFFF");
        // a refused FC16 writes nothing
        assert_eq!(handle(&st, &[3, 0, 49, 0, 1]), vec![3, 2, 0x01, 0xEA]);
    }

    #[test]
    fn device_id() {
        let r = handle(&sim(), &[0x2B, 0x0E, 0x01, 0x00]);
        assert_eq!(&r[..7], &[0x2B, 0x0E, 0x01, 0x01, 0x00, 0x00, 3]);
        assert_eq!(&r[7..15], &[0, 6, b'r', b'e', b'g', b'b', b'e', b'e']);
    }
}
