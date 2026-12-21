use regbee::probe::{probe, ProbeOptions, Zone};
use regbee::scan::{parse_hosts, parse_u8_list, scan_tcp, TcpScanOptions};
use regbee::sim::{spawn, SimConfig};
use regbee::transport::{open_tcp_client, Framing};
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

fn run(framing: Framing) {
    let addr = spawn(SimConfig { bind: "127.0.0.1:0".into(), unit: 7, framing }).unwrap();
    let t = Duration::from_millis(300);

    // Scan: must find unit 7 only.
    let IpAddr::V4(ip) = addr.ip() else { panic!() };
    let opt = TcpScanOptions { port: addr.port(), units: parse_u8_list("1-10").unwrap(), framing, timeout: t, threads: 2 };
    let found = scan_tcp(vec![ip], &opt, &|_| {});
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].unit, 7);
    assert_eq!(found[0].device_id.as_ref().unwrap()[1].value, "SIM-001");

    // Probe: table known from the simulator.
    let mut c = open_tcp_client(SocketAddr::from(addr), framing, 7, t).unwrap();
    let o = ProbeOptions { max_address: 1000, delay: Duration::ZERO, zones: Zone::ALL.to_vec(), allow_write: true, granularity: 1, ..Default::default() };
    let r = probe(&mut c, "test", &o, &mut |_| {});
    let z = |n: &str| r.zones.iter().find(|z| z.zone == n).unwrap();
    let spans = |n: &str| z(n).ranges.iter().map(|r| (r.start, r.end)).collect::<Vec<_>>();
    assert_eq!(spans("holding_registers"), vec![(0, 49), (200, 209)]);
    assert_eq!(spans("input_registers"), vec![(100, 119)]);
    assert_eq!(spans("coils"), vec![(0, 31)]);
    assert_eq!(spans("discrete_inputs"), vec![(0, 15)]);
    assert_eq!(z("holding_registers").ranges[0].values[5], 50);
    assert!(r.write_tests.len() == 2 && r.write_tests.iter().all(|w| w.ok), "{:?}", r.write_tests);
}

#[test] fn tcp() { run(Framing::Tcp) }
#[test] fn rtu_over_tcp() { run(Framing::RtuOverTcp) }
#[test] fn hosts() {
    assert_eq!(parse_hosts("192.168.1.0/24").unwrap().len(), 254);
    assert_eq!(parse_hosts("10.0.0.5-20").unwrap().len(), 16);
    assert!(parse_hosts("10.0.0.0/8").is_err());
}

#[test]
fn address_base() {
    use regbee::protocol::FC_READ_HOLDING;
    let addr = spawn(SimConfig { bind: "127.0.0.1:0".into(), unit: 1, framing: Framing::Tcp }).unwrap();
    let t = Duration::from_millis(300);
    let mut c = open_tcp_client(SocketAddr::from(addr), Framing::Tcp, 1, t).unwrap();
    // base 0: address 5 = register 5 on the wire = 50 (simulator: value = address x 10)
    assert_eq!(c.read_regs(FC_READ_HOLDING, 5, 1).unwrap(), vec![50]);
    // base 1: address 6 of the manual is address 5 on the wire
    c.address_base = 1;
    assert_eq!(c.read_regs(FC_READ_HOLDING, 6, 1).unwrap(), vec![50]);
    // base 1: address 0 does not exist
    assert!(c.read_regs(FC_READ_HOLDING, 0, 1).is_err());
    // exploration: displayed addresses are shifted by 1 (0..=49 on the wire becomes 1..=50)
    let o = ProbeOptions { max_address: 300, delay: Duration::ZERO, zones: vec![Zone::HoldingRegisters], allow_write: false, granularity: 1, ..Default::default() };
    let r = probe(&mut c, "t", &o, &mut |_| {});
    let spans: Vec<_> = r.zones[0].ranges.iter().map(|r| (r.start, r.end)).collect();
    assert_eq!(spans, vec![(1, 50), (201, 210)]);
}

/// FC05 / FC06 / FC16 through the real client, on both framings: the write is
/// confirmed, then read back identical.
#[test]
fn writes_all_functions() {
    use regbee::protocol::{FC_READ_COILS, FC_READ_HOLDING};
    for framing in [Framing::Tcp, Framing::RtuOverTcp] {
        let addr = spawn(SimConfig { bind: "127.0.0.1:0".into(), unit: 3, framing }).unwrap();
        let mut c = open_tcp_client(SocketAddr::from(addr), framing, 3, Duration::from_millis(500)).unwrap();
        c.write_single_coil(4, true).unwrap();
        assert_eq!(c.read_bits(FC_READ_COILS, 4, 1).unwrap(), vec![true], "{framing:?}");
        c.write_single_coil(4, false).unwrap();
        assert_eq!(c.read_bits(FC_READ_COILS, 4, 1).unwrap(), vec![false], "{framing:?}");
        c.write_single_reg(10, 0xBEEF).unwrap();
        assert_eq!(c.read_regs(FC_READ_HOLDING, 10, 1).unwrap(), vec![0xBEEF], "{framing:?}");
        c.write_multiple_regs(20, &[1, 2, 3, 0xFFFF]).unwrap();
        assert_eq!(c.read_regs(FC_READ_HOLDING, 20, 4).unwrap(), vec![1, 2, 3, 0xFFFF], "{framing:?}");
        // refused write: exception, and the link stays usable
        assert!(c.write_multiple_regs(48, &[1, 2, 3]).is_err());
        assert_eq!(c.read_regs(FC_READ_HOLDING, 48, 2).unwrap(), vec![480, 490], "{framing:?}");
    }
}
