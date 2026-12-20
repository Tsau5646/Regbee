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
    let fc = pdu[0];
    let mut st = st.lock().unwrap();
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
            if (0..qty).any(|i| !st.holding.contains_key(&(addr + i as u16))) {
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
        // FC 1-6 requests are 8 bytes (address, 5-byte PDU, CRC), 0x2B is 7; FC16 is not handled here.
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
                    _ => 4,
                };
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
