use anyhow::{bail, Context, Result};
use clap::{Args, Parser, Subcommand, ValueEnum};
use regbee::decode::{compare, decode, parse_frame, parse_hex, ByteOrder, DataFormat, Payload};
use regbee::probe::{probe, ProbeOptions, Zone};
use regbee::protocol::Client;
use regbee::scan::*;
use regbee::sim::{self, SimConfig};
use regbee::transport::*;
use regbee::verify::{run_plan, Plan};
use std::time::Duration;

#[derive(Parser)]
#[command(name = "regbee", version, about = "Scanner Modbus (TCP / RTU / RTU over TCP) et testeur de table de registres")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Cherche des appareils Modbus
    #[command(subcommand)]
    Scan(ScanCmd),
    /// Explore la table Modbus d'un appareil connu
    Probe(ProbeArgs),
    /// Liste les ports série détectés
    Ports,
    /// Décode une trame hexa (Modbus TCP, RTU, PDU ou données brutes) et la compare à une valeur attendue
    Decode(DecodeArgs),
    /// Rejoue un plan de lecture (JSON) sur un appareil : code de sortie 1 si une lecture échoue
    Verify(VerifyArgs),
    /// Lance un appareil Modbus simulé pour s'entraîner
    Sim(SimArgs),
}

#[derive(Subcommand)]
enum ScanCmd {
    /// Scan réseau : plage IP, port ouvert puis sondage des adresses esclaves
    Net {
        /// Ex : 192.168.1.0/24, 10.0.0.5-10.0.0.20, 10.0.0.5-20, 10.0.0.7
        range: String,
        #[arg(long, default_value_t = 502)]
        port: u16,
        #[arg(long, value_enum, default_value_t = Framing::Tcp)]
        framing: Framing,
        /// Adresses esclaves à sonder (ex : 1-247). Défaut : 1,0,255
        #[arg(long, default_value = "1,0,255")]
        units: String,
        #[arg(long, default_value_t = 500)]
        timeout_ms: u64,
        #[arg(long, default_value_t = 64)]
        threads: usize,
        /// Résultat final en JSON
        #[arg(long)]
        json: bool,
    },
    /// Scan série RTU (RS-485 / USB) : ports, vitesses, parités, adresses esclaves
    Serial {
        /// Ports (ex : /dev/ttyUSB0,COM3). Défaut : tous les ports détectés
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
    /// Modbus TCP : host[:port]
    #[arg(long, group = "target")]
    tcp: Option<String>,
    /// RTU over TCP : host[:port]
    #[arg(long, group = "target")]
    rtu_tcp: Option<String>,
    /// RTU série : /dev/ttyUSB0, COM3…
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
    /// Numérotation des adresses : 0 = adresse sur le fil (défaut), 1 = comme un manuel (registre n° 1 = adresse 1, envoyée 0 sur le fil)
    #[arg(long, default_value_t = 0, value_parser = clap::value_parser!(u16).range(0..=1))]
    address_base: u16,
}

#[derive(Args)]
struct VerifyArgs {
    /// Fichier de plan de test (JSON)
    plan: String,
    #[command(flatten)]
    target: TargetArgs,
    /// Résultat en JSON
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
struct DecodeArgs {
    /// Trame en hexa : "01 03 04 42 F6 E9 79 ..." (espaces, 0x et virgules acceptés)
    hex: String,
    /// Format dans lequel lire la valeur (sinon : tableau de tous les formats)
    #[arg(long, value_enum)]
    format: Option<DataFormat>,
    #[arg(long, value_enum, default_value_t = ByteOrder::Abcd)]
    order: ByteOrder,
    /// Valeur attendue : code de sortie 1 si elle diffère (nécessite --format)
    #[arg(long)]
    expect: Option<String>,
    #[arg(long, default_value_t = 0.0)]
    tolerance: f64,
    #[arg(long, default_value_t = 1.0)]
    scale: f64,
    #[arg(long, default_value_t = 0.0)]
    offset: f64,
    /// Index du premier registre à décoder dans la trame
    #[arg(long, default_value_t = 0)]
    skip: usize,
}

#[derive(Args)]
struct ProbeArgs {
    #[command(flatten)]
    target: TargetArgs,
    /// Dernière adresse à explorer + 1 (max 65536)
    #[arg(long, default_value_t = 1000)]
    max_address: u32,
    /// Granularité (1 = exact ; 8 ou 16 = beaucoup plus rapide sur de grandes plages, au prix d'une précision réduite)
    #[arg(long, default_value_t = 1)]
    granularity: u32,
    /// Pause entre requêtes (ms) pour ménager l'appareil
    #[arg(long, default_value_t = 0)]
    delay_ms: u64,
    /// Autorise un test d'ÉCRITURE réversible (1 coil + 1 holding register). Dangereux sur un équipement en service !
    #[arg(long)]
    allow_write: bool,
    /// Fichier de sortie (sinon : résumé à l'écran uniquement)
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
    println!("[TROUVÉ] {:<12} {:<28} unit {:<3} {}  {}", f.transport, f.target, f.unit, f.response, id);
}

fn finish(found: &[Found], json: bool) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string_pretty(found)?);
    } else {
        eprintln!("\n{} appareil(s) trouvé(s).", found.len());
        if !found.is_empty() {
            eprintln!("Étape suivante : regbee probe --help");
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
        bail!("indique une cible : --tcp, --rtu-tcp ou --serial")
    }
}

fn main() -> Result<()> {
    match Cli::parse().cmd {
        Cmd::Scan(ScanCmd::Net { range, port, framing, units, timeout_ms, threads, json }) => {
            let hosts = parse_hosts(&range)?;
            let units = parse_u8_list(&units).context("--units invalide")?;
            eprintln!("Scan de {} hôte(s), port {port}, {} adresse(s) esclave par hôte…", hosts.len(), units.len());
            let opt = TcpScanOptions { port, units, framing, timeout: ms(timeout_ms), threads };
            let found = scan_tcp(hosts, &opt, &print_found);
            finish(&found, json)
        }
        Cmd::Scan(ScanCmd::Serial { ports, bauds, parities, stop_bits, units, timeout_ms, json }) => {
            let ports = if ports.is_empty() { list_serial_ports() } else { ports };
            if ports.is_empty() {
                bail!("aucun port série détecté (précise --ports)");
            }
            let units = parse_u8_list(&units).context("--units invalide")?;
            eprintln!("Scan série : {ports:?} × {bauds:?} bauds × {} parité(s) × {} adresse(s)… (peut être long)", parities.len(), units.len());
            let opt = SerialScanOptions { bauds, parities, stop_bits, units, timeout: ms(timeout_ms) };
            let found = scan_serial(ports, &opt, &print_found);
            finish(&found, json)
        }
        Cmd::Ports => {
            let p = list_serial_ports();
            if p.is_empty() {
                println!("Aucun port série détecté.");
            }
            p.iter().for_each(|x| println!("{x}"));
            Ok(())
        }
        Cmd::Decode(a) => decode_cmd(a),
        Cmd::Verify(a) => {
            let plan: Plan = serde_json::from_str(&std::fs::read_to_string(&a.plan).with_context(|| format!("lecture de {}", a.plan))?)
                .context("plan de test JSON invalide")?;
            let (mut client, target) = connect(&a.target)?;
            let results = run_plan(&mut client, &plan);
            let failed = results.iter().filter(|r| !r.ok).count();
            if a.json {
                println!("{}", serde_json::to_string_pretty(&results)?);
            } else {
                println!("Cible : {target} (unit {})", a.target.unit);
                for r in &results {
                    println!("[{}] {:<28} @{:<5} lu={:<14} {}", if r.ok { " OK " } else { "ÉCHEC" }, r.name, r.address, r.value.clone().unwrap_or_else(|| "-".into()), if r.ok { String::new() } else { r.detail.clone() });
                }
                println!("\n{} test(s), {} réussi(s), {} échec(s).", results.len(), results.len() - failed, failed);
            }
            if failed > 0 {
                std::process::exit(1);
            }
            Ok(())
        }
        Cmd::Probe(a) => {
            let (mut client, target) = connect(&a.target)?;
            if a.max_address == 0 || a.max_address > 65536 {
                bail!("--max-address doit être entre 1 et 65536");
            }
            let opt = ProbeOptions { max_address: a.max_address, delay: ms(a.delay_ms), zones: Zone::ALL.to_vec(), allow_write: a.allow_write, granularity: a.granularity };
            let report = probe(&mut client, &target, &opt, &mut |m| eprintln!("  … {m}"));
            report.print_summary();
            if let Some(path) = &a.output {
                let content = match a.format {
                    Fmt::Json => serde_json::to_string_pretty(&report)?,
                    Fmt::Csv => report.to_csv(),
                };
                std::fs::write(path, content).with_context(|| format!("écriture de {path}"))?;
                eprintln!("\nRapport écrit dans {path}");
            }
            Ok(())
        }
        Cmd::Sim(a) => {
            let addr = sim::spawn(SimConfig { bind: a.bind, unit: a.unit, framing: a.framing }).context("démarrage du simulateur")?;
            eprintln!("Simulateur à l'écoute sur {addr} (unit {}, {:?}). Ctrl+C pour arrêter.", a.unit, a.framing);
            loop {
                std::thread::park();
            }
        }
    }
}

fn decode_cmd(a: DecodeArgs) -> Result<()> {
    let bytes = parse_hex(&a.hex).map_err(|e| anyhow::anyhow!(e))?;
    let frame = parse_frame(&bytes).map_err(|e| anyhow::anyhow!(e))?;
    println!("Trame : {}", frame.kind);
    if let Some(u) = frame.unit {
        println!("  adresse esclave : {u}");
    }
    if let Some(f) = frame.function {
        println!("  fonction        : 0x{f:02X}");
    }
    if let Some(c) = frame.crc_ok {
        println!("  CRC             : {}", if c { "valide" } else { "INVALIDE" });
    }
    let regs = match frame.payload {
        Payload::Registers(r) => r,
        Payload::Exception(c) => bail!("la trame est une réponse d'exception 0x{c:02X} ({})", regbee::protocol::exception_name(c)),
        Payload::Bits(b) => {
            println!("  bits : {}", b.iter().map(|&x| if x { '1' } else { '0' }).collect::<String>());
            return Ok(());
        }
        Payload::Request { fc, address, quantity } => {
            println!("  requête FC{fc:02} : adresse {address}, quantité {quantity}");
            return Ok(());
        }
        Payload::Other(d) => bail!("fonction non décodable ({} octets de données)", d.len()),
    };
    println!("  registres       : {}", regs.iter().map(|r| format!("0x{r:04X}")).collect::<Vec<_>>().join(" "));
    let regs = regs.get(a.skip..).context("--skip dépasse le nombre de registres")?;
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
            println!("\nValeur ({}, {:?}) : {v}", fmt.label(), a.order);
            if let Some(exp) = &a.expect {
                let verdict = compare(&v, exp, a.tolerance, a.scale, a.offset);
                if verdict.is_ok() {
                    println!("Comparaison avec « {exp} » : OK");
                } else {
                    println!("Comparaison avec « {exp} » : ÉCHEC : {}", verdict.message());
                    std::process::exit(1);
                }
            }
            Ok(())
        }
    }
}
