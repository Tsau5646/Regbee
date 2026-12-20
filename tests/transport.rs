//! TCP transports facing a device that answers late.

use regbee::protocol::{crc16, FC_READ_HOLDING};
use regbee::transport::{open_tcp_client, Framing};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_millis(200);
const LATE: Duration = Duration::from_millis(400);

/// Simulated device: the very first request gets its answer AFTER the client's timeout,
/// the next ones at once. Each register read holds its address, to spot a shift.
fn slow_first_device(framing: Framing) -> SocketAddr {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    let first = Arc::new(AtomicBool::new(true));
    thread::spawn(move || {
        for s in l.incoming().flatten() {
            let first = first.clone();
            thread::spawn(move || serve(s, framing, &first));
        }
    });
    addr
}

fn serve(mut s: TcpStream, framing: Framing, first: &AtomicBool) {
    loop {
        // Request: MBAP (7) + PDU (5) on TCP, address + PDU (5) + CRC on RTU.
        let mut req = vec![0u8; if framing == Framing::Tcp { 12 } else { 8 }];
        if s.read_exact(&mut req).is_err() {
            return;
        }
        let pdu = if framing == Framing::Tcp { &req[7..] } else { &req[1..6] };
        let reg = u16::from_be_bytes([pdu[1], pdu[2]]);
        let body = [FC_READ_HOLDING, 2, (reg >> 8) as u8, reg as u8];
        let frame = if framing == Framing::Tcp {
            let mut f = req[..4].to_vec();
            f.extend(5u16.to_be_bytes());
            f.push(req[6]);
            f.extend(body);
            f
        } else {
            let mut f = vec![req[0]];
            f.extend(body);
            let crc = crc16(&f);
            f.extend(crc.to_le_bytes());
            f
        };
        if first.swap(false, Ordering::SeqCst) {
            thread::sleep(LATE);
        }
        if s.write_all(&frame).is_err() {
            return;
        }
    }
}

fn reads_after_a_late_answer(framing: Framing) {
    let mut c = open_tcp_client(slow_first_device(framing), framing, 1, TIMEOUT).unwrap();
    assert!(c.read_regs(FC_READ_HOLDING, 10, 1).is_err(), "the first answer comes too late");
    // Let the late answer arrive: it must not be taken for any of the next ones.
    thread::sleep(LATE);
    for reg in [20u16, 30, 40, 50] {
        assert_eq!(c.read_regs(FC_READ_HOLDING, reg, 1).unwrap(), vec![reg], "{framing:?}: read @{reg} shifted");
    }
}

#[test]
fn tcp_recovers_after_late_answer() {
    reads_after_a_late_answer(Framing::Tcp);
}

#[test]
fn rtu_over_tcp_never_returns_a_stale_answer() {
    reads_after_a_late_answer(Framing::RtuOverTcp);
}
