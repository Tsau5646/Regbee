use anyhow::{bail, Context, Result};
use clap::{Args, Parser, Subcommand, ValueEnum};
use regbee::decode::{compare, decode, parse_frame, parse_hex, ByteOrder, DataFormat, Payload};
use regbee::prefs::{colon, set_lang, tr, Lang};
use regbee::probe::{probe, ProbeOptions, Zone};
use regbee::protocol::Client;
use regbee::scan::*;
use regbee::sim::{self, SimConfig};
use regbee::transport::*;
use regbee::verify::run_plan;
use std::time::Duration;

#[derive(Parser)]
#[command(name = "regbee", version, about = "Modbus scanner (TCP / RTU / RTU over TCP) and register table tester")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Find Modbus devices
    #[command(subcommand)]
    Scan(ScanCmd),
    /// Explore the Modbus table of a known device
    Probe(ProbeArgs),
    /// List the detected serial ports
    Ports,
    /// Decode a hex frame (Modbus TCP, RTU, PDU or raw data) and compare it with an expected value
    Decode(DecodeArgs),
    /// Replay a read plan or a device profile (JSON) on a device: exit code 1 if a read fails
    Verify(VerifyArgs),
    /// Start a simulated Modbus device for practice
    Sim(SimArgs),
}

#[derive(Subcommand)]
enum ScanCmd {
    /// Network scan: IP range, open port, then probe of the slave addresses
    Net {
        /// E.g. 192.168.1.0/24, 10.0.0.5-10.0.0.20, 10.0.0.5-20, 10.0.0.7
        range: String,
        #[arg(long, default_value_t = 502)]
        port: u16,
        #[arg(long, value_enum, default_value_t = Framing::Tcp)]
        framing: Framing,
        /// Slave addresses to probe (e.g. 1-247). Default: 1,0,255
        #[arg(long, default_value = "1,0,255")]
        units: String,
        #[arg(long, default_value_t = 500)]
        timeout_ms: u64,
        #[arg(long, default_value_t = 64)]
        threads: usize,
        /// Final result as JSON
        #[arg(long)]
        json: bool,
    },
    /// Serial RTU scan (RS-485 / USB): ports, speeds, parities, slave addresses
    Serial {
        /// Ports (e.g. /dev/ttyUSB0,COM3). Default: every detected port
        #[arg(long, value_delimiter = ',')]
        ports: Vec<String>,
        #[arg(long, value_delimiter = ',', default_values_t = [9600u32, 19200])]
        bauds: Vec<u32>,
        #[arg(long, value_enum, value_delimiter = ',', default_values_t = [ParityArg::None, ParityArg::Even])]
        parities: Vec<ParityArg>,
        #[arg(long, value_delimiter = ',', default_values_t = [1u8])]
        stop_bits: Vec<u8>,
        #[arg(long, default_value = "1-247")]
        units: String,
        #[arg(long, default_value_t = 200)]
        timeout_ms: u64,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Args)]
struct TargetArgs {
    /// Modbus TCP: host[:port]
    #[arg(long, group = "target")]
    tcp: Option<String>,
    /// RTU over TCP: host[:port]
    #[arg(long, group = "target")]
    rtu_tcp: Option<String>,
    /// Serial RTU: /dev/ttyUSB0, COM3…
    #[arg(long, group = "target")]
    serial: Option<String>,
    #[arg(long, default_value_t = 9600)]
    baud: u32,
    #[arg(long, value_enum, default_value_t = ParityArg::None)]
    parity: ParityArg,
    #[arg(long, default_value_t = 1)]
    stop_bits: u8,
    #[arg(long, default_value_t = 1)]
    unit: u8,
    #[arg(long, default_value_t = 1000)]
    timeout_ms: u64,
    /// Address numbering: 0 = wire address (default), 1 = like a manual (register no. 1 = address 1, sent as 0)
    #[arg(long, default_value_t = 0, value_parser = clap::value_parser!(u16).range(0..=1))]
    address_base: u16,
}

#[derive(Args)]
struct VerifyArgs {
    /// Read plan or device profile (JSON)
    plan: String,
    #[command(flatten)]
    target: TargetArgs,
    /// Result as JSON
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
struct DecodeArgs {
    /// Hex frame: "01 03 04 42 F6 E9 79 ..." (spaces, 0x and commas accepted)
    hex: String,
    /// Format to read the value in (otherwise: table of every format)
    #[arg(long, value_enum)]
    format: Option<DataFormat>,
    #[arg(long, value_enum, default_value_t = ByteOrder::Abcd)]
    order: ByteOrder,
    /// Expected value: exit code 1 if it differs (requires --format)
    #[arg(long)]
    expect: Option<String>,
    #[arg(long, default_value_t = 0.0)]
    tolerance: f64,
    #[arg(long, default_value_t = 1.0)]
    scale: f64,
    #[arg(long, default_value_t = 0.0)]
    offset: f64,
    /// Index of the first register to decode in the frame
    #[arg(long, default_value_t = 0)]
    skip: usize,
}

#[derive(Args)]
struct ProbeArgs {
    #[command(flatten)]
    target: TargetArgs,
    /// First address to explore
    #[arg(long, default_value_t = 0)]
    start_address: u32,
    /// Last address to explore + 1 (max 65536)
    #[arg(long, default_value_t = 1000)]
    max_address: u32,
    /// Granularity (1 = exact; 8 or 16 = much faster on large ranges, at the cost of precision)
    #[arg(long, default_value_t = 1)]
    granularity: u32,
    /// Pause between requests (ms) to spare the device
    #[arg(long, default_value_t = 0)]
    delay_ms: u64,
    /// Allow a reversible WRITE test (1 coil + 1 holding register). Dangerous on equipment in service!
    #[arg(long)]
    allow_write: bool,
    /// Output file (otherwise: summary on screen only)
    #[arg(short, long)]
    output: Option<String>,
    #[arg(long, value_enum, default_value_t = Fmt::Json)]
    format: Fmt,
}

#[derive(Clone, Copy, ValueEnum)]
enum Fmt {
    Json,
    Csv,
}

#[derive(Args)]
struct SimArgs {
    #[arg(long, default_value = "127.0.0.1:5020")]
    bind: String,
    #[arg(long, default_value_t = 1)]
    unit: u8,
    #[arg(long, value_enum, default_value_t = Framing::Tcp)]
    framing: Framing,
}

fn ms(v: u64) -> Duration {
    Duration::from_millis(v)
}

fn print_found(f: &Found) {
    let id = f
        .device_id
        .as_ref()
        .map(|v| v.iter().map(|o| o.value.clone()).collect::<Vec<_>>().join(" / "))
        .unwrap_or_default();
    println!("[{}] {:<12} {:<28} unit {:<3} {}  {}", tr("TROUVÉ", "FOUND"), f.transport, f.target, f.unit, f.response, id);
}

fn finish(found: &[Found], json: bool) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string_pretty(found)?);
    } else {
        eprintln!("\n{} {}", found.len(), tr("appareil(s) trouvé(s).", "device(s) found."));
        if !found.is_empty() {
            eprintln!("{} regbee probe --help", tr("Étape suivante :", "Next step:"));
        }
    }
    Ok(())
}

fn connect(a: &TargetArgs) -> Result<(Client, String)> {
    let (mut c, label) = connect_raw(a)?;
    c.address_base = a.address_base;
    Ok((c, label))
}

fn connect_raw(a: &TargetArgs) -> Result<(Client, String)> {
    let t = ms(a.timeout_ms);
    if let Some(h) = &a.tcp {
        let addr = normalize_addr(h, 502);
        Ok((open_tcp_client(resolve_or_err(&addr)?, Framing::Tcp, a.unit, t).map_err(|e| anyhow::anyhow!("{e}"))?, format!("tcp://{addr}")))
    } else if let Some(h) = &a.rtu_tcp {
        let addr = normalize_addr(h, 502);
        Ok((open_tcp_client(resolve_or_err(&addr)?, Framing::RtuOverTcp, a.unit, t).map_err(|e| anyhow::anyhow!("{e}"))?, format!("rtu-over-tcp://{addr}")))
    } else if let Some(p) = &a.serial {
        let c = open_serial_client(p, a.baud, a.parity, a.stop_bits, a.unit, t).map_err(|e| anyhow::anyhow!("{e}"))?;
        Ok((c, format!("{p} @ {} 8{}{}", a.baud, a.parity.label(), a.stop_bits)))
    } else {
        bail!("{}", tr("indique une cible : --tcp, --rtu-tcp ou --serial", "give a target: --tcp, --rtu-tcp or --serial"))
    }
}

fn main() -> Result<()> {
    set_lang(Lang::from_system());
    match Cli::parse().cmd {
        Cmd::Scan(ScanCmd::Net { range, port, framing, units, timeout_ms, threads, json }) => {
            let hosts = parse_hosts(&range)?;
            let units = parse_u8_list(&units).context(tr("--units invalide", "invalid --units"))?;
            eprintln!("{} {} {}, port {port}, {} {}", tr("Scan de", "Scanning"), hosts.len(), tr("hôte(s)", "host(s)"), units.len(), tr("adresse(s) esclave par hôte…", "slave address(es) per host…"));
            let opt = TcpScanOptions { port, units, framing, timeout: ms(timeout_ms), threads };
            let found = scan_tcp(hosts, &opt, &print_found);
            finish(&found, json)
        }
        Cmd::Scan(ScanCmd::Serial { ports, bauds, parities, stop_bits, units, timeout_ms, json }) => {
            let ports = if ports.is_empty() { list_serial_ports() } else { ports };
            if ports.is_empty() {
                bail!("{}", tr("aucun port série détecté (précise --ports)", "no serial port detected (use --ports)"));
            }
            let units = parse_u8_list(&units).context(tr("--units invalide", "invalid --units"))?;
            eprintln!("{} {ports:?} × {bauds:?} baud × {} {} × {} {}", tr("Scan série :", "Serial scan:"), parities.len(), tr("parité(s)", "parity(ies)"), units.len(), tr("adresse(s)… (peut être long)", "address(es)… (may take a while)"));
            let opt = SerialScanOptions { bauds, parities, stop_bits, units, timeout: ms(timeout_ms) };
            let found = scan_serial(ports, &opt, &print_found);
            finish(&found, json)
        }
        Cmd::Ports => {
            let p = list_serial_ports();
            if p.is_empty() {
                println!("{}", tr("Aucun port série détecté.", "No serial port detected."));
            }
            p.iter().for_each(|x| println!("{x}"));
            Ok(())
        }
        Cmd::Decode(a) => decode_cmd(a),
        Cmd::Verify(a) => {
            let plan = regbee::profile::parse_plan(&std::fs::read_to_string(&a.plan).with_context(|| format!("{} {}", tr("lecture de", "reading"), a.plan))?)
                .map_err(|e| anyhow::anyhow!("{} {e}", tr("plan de lecture JSON invalide :", "invalid JSON read plan:")))?;
            let (mut client, target) = connect(&a.target)?;
            let results = run_plan(&mut client, &plan);
            let failed = results.iter().filter(|r| !r.ok).count();
            if a.json {
                println!("{}", serde_json::to_string_pretty(&results)?);
            } else {
                println!("{} {target} (unit {})", tr("Cible :", "Target:"), a.target.unit);
                for r in &results {
                    println!("[{}] {:<28} @{:<5} {}={:<14} {}", if r.ok { " OK  " } else { tr("ÉCHEC", "FAIL ") }, r.name, r.address, tr("lu", "read"), r.value.clone().unwrap_or_else(|| "-".into()), if r.ok { String::new() } else { r.detail.clone() });
                }
                println!("\n{} {}, {} {}, {} {}", results.len(), tr("lecture(s)", "read(s)"), results.len() - failed, tr("réussie(s)", "passed"), failed, tr("échec(s).", "failed."));
            }
            if failed > 0 {
                std::process::exit(1);
            }
            Ok(())
        }
        Cmd::Probe(a) => {
            let (mut client, target) = connect(&a.target)?;
            if a.max_address == 0 || a.max_address > 65536 {
                bail!("{}", tr("--max-address doit être entre 1 et 65536", "--max-address must be between 1 and 65536"));
            }
            if a.start_address >= a.max_address {
                bail!("{}", tr("--start-address doit être inférieure à --max-address", "--start-address must be lower than --max-address"));
            }
            let opt = ProbeOptions { start_address: a.start_address, max_address: a.max_address, delay: ms(a.delay_ms), zones: Zone::ALL.to_vec(), allow_write: a.allow_write, granularity: a.granularity, control: None };
            let report = probe(&mut client, &target, &opt, &mut |m| eprintln!("  … {m}"));
            report.print_summary();
            if let Some(path) = &a.output {
                let content = match a.format {
                    Fmt::Json => serde_json::to_string_pretty(&report)?,
                    Fmt::Csv => report.to_csv(),
                };
                std::fs::write(path, content).with_context(|| format!("{} {path}", tr("écriture de", "writing")))?;
                eprintln!("\n{} {path}", tr("Rapport écrit dans", "Report written to"));
            }
            Ok(())
        }
        Cmd::Sim(a) => {
            let addr = sim::spawn(SimConfig { bind: a.bind, unit: a.unit, framing: a.framing }).context(tr("démarrage du simulateur", "starting the simulator"))?;
            eprintln!("{} {addr} (unit {}, {:?}). {}", tr("Simulateur à l'écoute sur", "Simulator listening on"), a.unit, a.framing, tr("Ctrl+C pour arrêter.", "Ctrl+C to stop."));
            loop {
                std::thread::park();
            }
        }
    }
}

fn decode_cmd(a: DecodeArgs) -> Result<()> {
    let bytes = parse_hex(&a.hex).map_err(|e| anyhow::anyhow!(e))?;
    let frame = parse_frame(&bytes).map_err(|e| anyhow::anyhow!(e))?;
    println!("{} {}", tr("Trame :", "Frame:"), frame.kind);
    if let Some(u) = frame.unit {
        println!("  {} {u}", tr("adresse esclave :", "slave address:  "));
    }
    if let Some(f) = frame.function {
        println!("  {} 0x{f:02X}", tr("fonction        :", "function:       "));
    }
    if let Some(c) = frame.crc_ok {
        println!("  CRC{} {}", tr("             :", ":             "), if c { tr("valide", "valid") } else { tr("INVALIDE", "INVALID") });
    }
    let regs = match frame.payload {
        Payload::Registers(r) => r,
        Payload::Exception(c) => bail!("{} 0x{c:02X} ({})", tr("la trame est une réponse d'exception", "the frame is an exception response"), regbee::protocol::exception_name(c)),
        Payload::Bits(b) => {
            println!("  {} {}", tr("bits            :", "bits:           "), b.iter().map(|&x| if x { '1' } else { '0' }).collect::<String>());
            return Ok(());
        }
        Payload::Request { fc, address, quantity } => {
            println!("  {} FC{fc:02}{} {} {address}, {} {quantity}", tr("requête", "request"), colon(), tr("adresse", "address"), tr("quantité", "quantity"));
            return Ok(());
        }
        Payload::Other(d) => bail!("{} ({} {})", tr("fonction non décodable", "function not decodable"), d.len(), tr("octets de données", "data bytes")),
    };
    println!("  {} {}", tr("registres       :", "registers:      "), regs.iter().map(|r| format!("0x{r:04X}")).collect::<Vec<_>>().join(" "));
    let regs = regs.get(a.skip..).context(tr("--skip dépasse le nombre de registres", "--skip is beyond the number of registers"))?;
    match a.format {
        None => {
            println!("\n{:<14}{}", "format", ["ABCD", "CDAB", "BADC", "DCBA"].map(|o| format!("{o:<24}")).concat());
            for f in DataFormat::ALL.iter().filter(|f| f.regs().is_some() && f.regs().unwrap() <= regs.len()) {
                let cells: String = ByteOrder::ALL.iter().map(|&o| format!("{:<24}", decode(regs, *f, o).map(|v| v.to_string()).unwrap_or_else(|e| e))).collect();
                println!("{:<14}{cells}", f.label());
            }
            Ok(())
        }
        Some(fmt) => {
            let v = decode(regs, fmt, a.order).map_err(|e| anyhow::anyhow!(e))?;
            println!("\n{} ({}, {:?}){} {v}", tr("Valeur", "Value"), fmt.label(), a.order, colon());
            if let Some(exp) = &a.expect {
                let verdict = compare(&v, exp, a.tolerance, a.scale, a.offset);
                if verdict.is_ok() {
                    println!("{} {exp}{} OK", tr("Comparaison avec", "Comparison with"), colon());
                } else {
                    println!("{} {exp}{} {} {}", tr("Comparaison avec", "Comparison with"), colon(), tr("ÉCHEC :", "FAILED:"), verdict.message());
                    std::process::exit(1);
                }
            }
            Ok(())
        }
    }
}
