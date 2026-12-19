use regbee::probe::{probe, ProbeOptions, Zone};
use regbee::scan::{parse_hosts, parse_u8_list, scan_tcp, TcpScanOptions};
use regbee::sim::{spawn, SimConfig};
use regbee::transport::{open_tcp_client, Framing};
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

fn run(framing: Framing) {
    let addr = spawn(SimConfig { bind: "127.0.0.1:0".into(), unit: 7, framing }).unwrap();
    let t = Duration::from_millis(300);

    // Scan : doit trouver l'unit 7 seulement.
    let IpAddr::V4(ip) = addr.ip() else { panic!() };
    let opt = TcpScanOptions { port: addr.port(), units: parse_u8_list("1-10").unwrap(), framing, timeout: t, threads: 2 };
    let found = scan_tcp(vec![ip], &opt, &|_| {});
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].unit, 7);
    assert_eq!(found[0].device_id.as_ref().unwrap()[1].value, "SIM-001");

    // Probe : table connue du simulateur.
    let mut c = open_tcp_client(SocketAddr::from(addr), framing, 7, t).unwrap();
    let o = ProbeOptions { max_address: 1000, delay: Duration::ZERO, zones: Zone::ALL.to_vec(), allow_write: true, granularity: 1 };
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
    // base 0 : adresse 5 = registre 5 sur le fil = 50 (simulateur : valeur = adresse x 10)
    assert_eq!(c.read_regs(FC_READ_HOLDING, 5, 1).unwrap(), vec![50]);
    // base 1 : l'adresse 6 du manuel est l'adresse 5 sur le fil
    c.address_base = 1;
    assert_eq!(c.read_regs(FC_READ_HOLDING, 6, 1).unwrap(), vec![50]);
    // base 1 : l'adresse 0 n'existe pas
    assert!(c.read_regs(FC_READ_HOLDING, 0, 1).is_err());
    // exploration : les adresses affichées sont décalées de 1 (0..=49 sur le fil devient 1..=50)
    let o = ProbeOptions { max_address: 300, delay: Duration::ZERO, zones: vec![Zone::HoldingRegisters], allow_write: false, granularity: 1 };
    let r = probe(&mut c, "t", &o, &mut |_| {});
    let spans: Vec<_> = r.zones[0].ranges.iter().map(|r| (r.start, r.end)).collect();
    assert_eq!(spans, vec![(1, 50), (201, 210)]);
}
