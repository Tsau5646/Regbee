//! RTU over a serial line: t3.5 silences between frames and recovery after a late answer.
//! The tests use a pair of pseudo-terminals: no hardware needed.
#![cfg(unix)]

use regbee::protocol::{crc16, Client, FC_READ_HOLDING};
use regbee::transport::{rtu_silence, serial_client_from_port};
use serialport::{SerialPort, TTYPort};
use std::io::{Read, Write};
use std::thread;
use std::time::{Duration, Instant};

/// Silence the simulated slave requires before accepting a new frame (a bit less than the
/// t3.5 of 9600 baud, 4.01 ms, to leave the scheduler some margin).
const REQUIRED_GAP: Duration = Duration::from_micros(3_500);

/// Simulated RTU slave (unit 1, FC03): each register holds its address, to spot a shift.
/// - `gap`: a frame starting less than this after the end of its last answer is ignored, like
///   a real slave that merges it with the previous one (`None`: every frame is accepted);
/// - `late_first`: the first answer is sent after this delay (beyond the master's timeout).
fn slave(mut port: TTYPort, gap: Option<Duration>, late_first: Option<Duration>) {
    port.set_timeout(Duration::from_secs(5)).unwrap();
    let mut last_tx: Option<Instant> = None;
    let mut first = true;
    loop {
        let mut req = [0u8; 8];
        let mut n = 0;
        let mut started = Instant::now();
        while n < 8 {
            match port.read(&mut req[n..]) {
                Ok(0) => return,
                Ok(k) => {
                    if n == 0 {
                        started = Instant::now();
                    }
                    n += k;
                }
                Err(e) if e.kind() == std::io::ErrorKind::TimedOut => continue,
                Err(_) => return,
            }
        }
        if gap.zip(last_tx).is_some_and(|(gap, t)| started.duration_since(t) < gap) {
            continue; // frame too close to the previous one: ignored
        }
        let reg = u16::from_be_bytes([req[2], req[3]]);
        let mut resp = vec![1, FC_READ_HOLDING, 2, (reg >> 8) as u8, reg as u8];
        let crc = crc16(&resp);
        resp.extend(crc.to_le_bytes());
        if let Some(d) = late_first.filter(|_| first) {
            thread::sleep(d);
        }
        first = false;
        // no flush: the slave holds the master end of the pair, where tcdrain never returns on macOS
        if port.write_all(&resp).is_err() {
            return;
        }
        last_tx = Some(Instant::now());
    }
}

/// The client gets the slave end of the pair: it behaves like a real serial port (on macOS,
/// tcdrain on the master end never returns).
fn client(baud: u32, timeout: Duration, gap: Option<Duration>, late_first: Option<Duration>) -> Client {
    let (master, slave_end) = TTYPort::pair().expect("pseudo-terminal pair");
    thread::spawn(move || slave(master, gap, late_first));
    let mut port: Box<dyn SerialPort> = Box::new(slave_end);
    port.set_timeout(timeout).unwrap();
    serial_client_from_port(port, baud, 1, timeout)
}

/// Runs a test with a deadline: a blocked serial call fails the test instead of hanging it.
fn within(f: impl FnOnce() + Send + 'static) {
    let (tx, rx) = std::sync::mpsc::channel();
    let t = thread::spawn(move || {
        f();
        let _ = tx.send(());
    });
    match rx.recv_timeout(Duration::from_secs(30)) {
        Ok(()) => {}
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            if let Err(e) = t.join() {
                std::panic::resume_unwind(e);
            }
        }
        Err(_) => panic!("blocked for 30 s in a serial call"),
    }
}

#[test]
fn silence_values() {
    assert_eq!(rtu_silence(9600), Duration::from_micros(4_010));
    assert_eq!(rtu_silence(19_200), Duration::from_micros(2_005));
    assert_eq!(rtu_silence(115_200), Duration::from_micros(1_750), "above 19200 baud: fixed 1.75 ms");
}

#[test]
fn frames_are_spaced_by_t35() {
    within(|| {
        // 9600 baud: t3.5 = 4 ms, accepted by the strict slave on every frame
        let mut c = client(9600, Duration::from_millis(300), Some(REQUIRED_GAP), None);
        for a in 0..30u16 {
            assert_eq!(c.read_regs(FC_READ_HOLDING, a * 7, 1).unwrap(), vec![a * 7], "read {a}");
        }
    });
}

#[test]
fn strict_slave_really_rejects_close_frames() {
    // Check of the test itself: a slave asking for more silence than the master leaves must
    // ignore frames, otherwise the previous test would prove nothing. The master waits 1.75 ms
    // (high speed); the slave asks for 50 ms, so that even a slow machine sends too early.
    within(|| {
        let mut c = client(115_200, Duration::from_millis(100), Some(Duration::from_millis(50)), None);
        let failures = (0..10u16).filter(|&a| c.read_regs(FC_READ_HOLDING, a, 1).is_err()).count();
        assert!(failures > 0, "the strict slave should have refused frames too close together");
    });
}

#[test]
fn late_reply_is_not_taken_for_the_next() {
    // The 1st answer comes 150 ms after the master's timeout (300 ms). Without listening to the line
    // until it is silent, it would be read as the answer to the 2nd request: shifted value.
    // The master listens until 300 ms of silence, so the answer is expected between 300 and 600 ms:
    // 150 ms of margin on each side for slow machines (CI virtual machines).
    within(|| {
        let mut c = client(9600, Duration::from_millis(300), None, Some(Duration::from_millis(450)));
        assert!(c.read_regs(FC_READ_HOLDING, 111, 1).is_err(), "1st read: timeout");
        for a in [222u16, 333, 444] {
            assert_eq!(c.read_regs(FC_READ_HOLDING, a, 1).unwrap(), vec![a], "the late answer must not shift the reads");
        }
    });
}
