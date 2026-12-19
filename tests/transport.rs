//! Robustesse des transports TCP face à un appareil qui répond en retard.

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

/// Appareil simulé : la toute première requête reçoit sa réponse APRÈS le délai du client,
/// les suivantes immédiatement. Chaque registre lu vaut son adresse, pour repérer un décalage.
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
        // Requête : MBAP (7) + PDU (5) en TCP, adresse + PDU (5) + CRC en RTU.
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
    assert!(c.read_regs(FC_READ_HOLDING, 10, 1).is_err(), "la première réponse arrive trop tard");
    // On laisse arriver la réponse tardive : elle ne doit être prise pour aucune des suivantes.
    thread::sleep(LATE);
    for reg in [20u16, 30, 40, 50] {
        assert_eq!(c.read_regs(FC_READ_HOLDING, reg, 1).unwrap(), vec![reg], "{framing:?} : lecture @{reg} décalée");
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
