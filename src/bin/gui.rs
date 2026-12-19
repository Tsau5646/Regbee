//! Fenêtre de regbee : liste d'appareils, table d'échange de chacun, vue en direct.

use eframe::egui::{self, Color32, Key, KeyboardShortcut, Modifiers, RichText};
use regbee::prefs::{tr, Lang, Prefs, Theme, UiMode};
use regbee::decode::*;
use regbee::probe::{probe, ProbeOptions, Zone};
use regbee::compare;
use regbee::project::*;
use regbee::protocol::{describe_request, Client, Exchange};
use regbee::report;
use regbee::write as wr;
use regbee::scan::*;
use regbee::transport::*;
use regbee::verify::*;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[path = "../gui/style.rs"]
mod style;
#[path = "../gui/table.rs"]
mod table;
#[path = "../gui/help.rs"]
mod help;

fn green() -> Color32 {
    crate::style::ok()
}
fn red() -> Color32 {
    crate::style::bad()
}
fn orange() -> Color32 {
    crate::style::warn()
}
fn grey() -> Color32 {
    crate::style::mute()
}

const MAX_EXPLORE_ROWS: usize = 500;

// Raccourcis : `COMMAND` = ⌘ sur macOS, Ctrl sous Windows et Linux (egui s'en charge).
const SC_NEW: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::N);
const SC_OPEN: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::O);
const SC_SAVE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::S);
const SC_EXPORT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::E);
const SC_READ: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::R);
const SC_JOURNAL: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::J);
const SC_LIVE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::L);
const SC_SIDE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::B);
const SC_KEYS: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Slash);
const SC_HELP: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::F1);
const SC_QUIT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Q);

// ------------------------------------------------------------------ état d'exécution

#[derive(Clone, Copy, PartialEq, Default)]
enum Status {
    #[default]
    Unknown,
    Detected,
    Online,
    Offline,
}

impl Status {
    fn color(self) -> Color32 {
        match self {
            Status::Unknown => grey(),
            Status::Detected => orange(),
            Status::Online => green(),
            Status::Offline => red(),
        }
    }
    fn label(self) -> &'static str {
        match self {
            Status::Unknown => tr("non vérifié", "not checked"),
            Status::Detected => tr("détecté par le scan", "found by the scan"),
            Status::Online => tr("en ligne", "online"),
            Status::Offline => tr("hors ligne", "offline"),
        }
    }
}

/// Compteurs de diagnostic de la liaison (depuis le début de la vue en direct ou la dernière remise à zéro).
#[derive(Default)]
struct Diag {
    cycles: u64,
    connects: u64,
    connect_ms: Option<f64>,
    ping_ms: Option<f64>,
    requests: u64,
    ok: u64,
    exceptions: u64,
    timeouts: u64,
    other: u64,
    conn_errors: u64,
    last_error: Option<(String, Instant)>,
    last_cycle_ms: f64,
    last_rows: usize,
    last_avg_ms: f64,
    max_avg_ms: f64,
    sum_avg_ms: f64,
    n_avg: u64,
    /// Résultat des 20 dernières requêtes (true = réponse obtenue), la plus récente à la fin.
    win: std::collections::VecDeque<bool>,
}

impl Diag {
    const WIN: usize = 20;
    fn push(&mut self, ok: bool) {
        if self.win.len() >= Self::WIN {
            self.win.pop_front();
        }
        self.win.push_back(ok);
    }
    fn fails(&self) -> usize {
        self.win.iter().filter(|x| !**x).count()
    }
    /// Liaison instable : plus de 2 échecs sur les 20 dernières requêtes (se lève toute seule).
    fn unstable(&self) -> bool {
        self.fails() > 2
    }
}

#[derive(Default)]
struct Rt {
    status: Option<Status>,
    results: Vec<CheckResult>,
    last: Option<Instant>,
    error: Option<String>,
    diag: Diag,
}

struct LiveData {
    results: Vec<CheckResult>,
    cycle_ms: f64,
    connect_ms: Option<f64>,
}

/// Une étape du test de connexion de l'assistant d'ajout.
#[derive(Clone)]
struct WizTest {
    /// Some(true) = réussi, Some(false) = échec, None = non testé.
    ok: Option<bool>,
    label: String,
    detail: String,
}

/// Teste une liaison pas à pas : port/réseau ouvert, l'appareil répond, trame valide.
fn wiz_test(conn: &Conn, ports: &[String], pname: &str) -> Vec<WizTest> {
    let t = |ok: Option<bool>, label: &str, detail: String| WizTest { ok, label: label.to_string(), detail };
    let serial = conn.link == Link::Serial;
    let l1 = if serial { tr("Port ouvert", "Port open") } else { tr("Connexion réseau", "Network connection") };
    let l2 = tr("L'appareil répond", "The device answers");
    let l3 = if conn.link == Link::Tcp { tr("Réponse valide", "Valid answer") } else { tr("Trame valide (CRC)", "Valid frame (CRC)") };
    let skipped = |from: usize, mut v: Vec<WizTest>| {
        for (i, l) in [l2, l3].iter().enumerate() {
            if i + 2 > from {
                v.push(t(None, l, tr("non testé", "not tested").into()));
            }
        }
        v
    };
    if serial && !ports.iter().any(|p| *p == conn.serial) {
        return skipped(1, vec![t(Some(false), l1, format!("{} {}", if conn.serial.is_empty() { "—" } else { &conn.serial }, tr(": introuvable", ": not found")))]);
    }
    let t0 = Instant::now();
    let mut c = match conn.connect() {
        Ok(c) => c,
        Err(e) => return skipped(1, vec![t(Some(false), l1, e)]),
    };
    let mut v = vec![t(Some(true), l1, if serial { pname.to_string() } else { format!("{} {}", tr("établie en", "established in"), fmt_ms(t0.elapsed().as_secs_f64() * 1000.0)) })];
    let t1 = Instant::now();
    match c.read_regs(regbee::protocol::FC_READ_HOLDING, c.address_base, 1) {
        Ok(_) => {
            v.push(t(Some(true), l2, format!("{} {}", tr("en", "in"), fmt_ms(t1.elapsed().as_secs_f64() * 1000.0))));
            v.push(t(Some(true), l3, tr("lecture FC03 de 1 registre", "FC03 read of 1 register").into()));
        }
        Err(regbee::protocol::Error::Exception(code)) => {
            v.push(t(Some(true), l2, format!("{} {}", tr("en", "in"), fmt_ms(t1.elapsed().as_secs_f64() * 1000.0))));
            v.push(t(Some(true), l3, format!("{} 0x{code:02X} ({})", tr("exception Modbus", "Modbus exception"), tr("l'adresse de départ n'existe pas, mais l'appareil répond", "the start address does not exist, but the device answers"))));
        }
        Err(e) => return skipped(2, { v.push(t(Some(false), l2, e.to_string())); v }),
    }
    v
}

enum Msg {
    WizTested(Vec<WizTest>),
    Found(Found),
    ScanDone(String),
    Ping(u64, Result<f64, String>),
    Live(u64, Result<LiveData, String>),
    LiveStopped(u64),
    Explored(u64, Result<Vec<Check>, String>),
    Log(u64, Exchange),
    /// Fin d'une écriture : déroulé des étapes.
    Written(u64, Vec<wr::Step>),
}

/// Fenêtre d'écriture (ou simple déverrouillage quand `check` est vide).
struct WriteDlg {
    dev: u64,
    check: Option<Check>,
    text: String,
    gate: String,
    verify: bool,
    reversible: bool,
    steps: Option<Vec<wr::Step>>,
    busy: bool,
}

/// Mot à taper pour activer l'écriture sur un appareil.
const WRITE_WORD: &str = "Regbee";

/// Une ligne du journal des échanges.
struct JEntry {
    dev: String,
    ex: Exchange,
}

const JOURNAL_MAX: usize = 1000;

/// Ligne épinglée pour la comparaison : (appareil, zone, adresse sur le fil).
type PinKey = (u64, String, u16);

/// Point figé : valeurs affichées au moment du « Figer ».
struct Snap {
    at: std::time::SystemTime,
    vals: HashMap<PinKey, String>,
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02X}")).collect::<Vec<_>>().join(" ")
}

/// Heure UTC « hh:mm:ss.mmm » d'un échange.
fn hms_ms(t: std::time::SystemTime) -> String {
    let ms = t.duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_millis()).unwrap_or(0);
    format!("{}.{ms:03}", &report::utc_string(t)[11..])
}

impl JEntry {
    fn is_err(&self) -> bool {
        self.ex.error.is_some()
    }
    fn line(&self) -> String {
        let resp = match (&self.ex.response, &self.ex.error) {
            (Some(r), None) => format!("← {}", hex(r)),
            (Some(r), Some(e)) => format!("← {}  ✗ {e}", hex(r)),
            (None, Some(e)) => format!("✗ {e}"),
            (None, None) => "✗".into(),
        };
        format!("{}  {:<10} u{:<3} {:<16} → {}  {}  ({:.0} ms)", hms_ms(self.ex.at), self.dev, self.ex.unit, describe_request(&self.ex.request), hex(&self.ex.request), resp, self.ex.ms)
    }
}

/// Branche le journal sur un client : chaque échange part vers l'interface.
fn attach_log(c: &mut Client, id: u64, tx: &Sender<Msg>, ctx: &egui::Context) {
    let (tx, ctx) = (tx.clone(), ctx.clone());
    c.sink = Some(Box::new(move |ex| {
        let _ = tx.send(Msg::Log(id, ex));
        ctx.request_repaint();
    }));
}

struct Live {
    dev: u64,
    once: bool,
    stop: Arc<AtomicBool>,
    checks: Arc<Mutex<Vec<Check>>>,
    interval_ms: Arc<AtomicU64>,
}

enum Confirm {
    DeleteDevice(u64),
    NewProject,
}

/// « 0.3 ms » pour les temps très courts, « 42 ms » sinon.
fn fmt_ms(x: f64) -> String {
    if x < 10.0 {
        format!("{x:.1} ms")
    } else {
        format!("{x:.0} ms")
    }
}

fn responded(r: &CheckResult) -> bool {
    !r.raw.is_empty() || r.detail.contains("exception")
}

fn sleep_or_stop(stop: &AtomicBool, ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end && !stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Lecture répétée de la table d'un appareil (vue en direct).
fn live_loop(conn: Conn, id: u64, l: (Arc<Mutex<Vec<Check>>>, Arc<AtomicU64>, Arc<AtomicBool>), once: bool, tx: Sender<Msg>, ctx: egui::Context) {
    let (checks, interval, stop) = l;
    let mut client: Option<Client> = None;
    let mut connect_ms: Option<f64> = None;
    'outer: while !stop.load(Ordering::Relaxed) {
        if client.is_none() {
            let t = Instant::now();
            match conn.connect() {
                Ok(mut c) => {
                    attach_log(&mut c, id, &tx, &ctx);
                    client = Some(c);
                    connect_ms = Some(t.elapsed().as_secs_f64() * 1000.0);
                }
                Err(e) => {
                    let _ = tx.send(Msg::Live(id, Err(e)));
                    ctx.request_repaint();
                    if once {
                        break;
                    }
                    sleep_or_stop(&stop, interval.load(Ordering::Relaxed));
                    continue;
                }
            }
        }
        let list = checks.lock().unwrap().clone();
        let mut res = Vec::with_capacity(list.len());
        let t0 = Instant::now();
        for ch in &list {
            if stop.load(Ordering::Relaxed) {
                break 'outer;
            }
            res.push(run_check(client.as_mut().unwrap(), ch));
        }
        // Plus aucune réponse : on se reconnecte au prochain tour.
        if !res.is_empty() && !res.iter().any(responded) {
            client = None;
        }
        let cycle_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let _ = tx.send(Msg::Live(id, Ok(LiveData { results: res, cycle_ms, connect_ms: connect_ms.take() })));
        ctx.request_repaint();
        if once {
            break;
        }
        sleep_or_stop(&stop, interval.load(Ordering::Relaxed));
    }
    let _ = tx.send(Msg::LiveStopped(id));
    ctx.request_repaint();
}

/// Transforme le rapport d'exploration en lignes de table.
fn rows_from_report(r: &regbee::probe::Report) -> Vec<Check> {
    let mut rows = Vec::new();
    for z in &r.zones {
        let (zone, title) = match z.zone {
            "holding_registers" => ("holding", "Holding"),
            "input_registers" => ("input", "Input"),
            "coils" => ("coil", "Coil"),
            _ => ("discrete", "Discrete"),
        };
        for range in &z.ranges {
            for a in range.start as u32..=range.end as u32 {
                rows.push(Check { name: format!("{title} {a}"), zone: zone.into(), address: a as u16, format: DataFormat::U16, order: ByteOrder::Abcd, count: None, scale: 1.0, offset: 0.0, group: String::new(), addr_style: Default::default(), unit: String::new() });
            }
        }
    }
    rows
}

fn new_check(n: usize) -> Check {
    Check { name: format!("{} {n}", tr("Ligne", "Row")), zone: "holding".into(), address: 0, format: DataFormat::U16, order: ByteOrder::Abcd, count: None, scale: 1.0, offset: 0.0, group: String::new(), addr_style: Default::default(), unit: String::new() }
}

/// Réglages de décodage pour l'outil « trame hexa ».
struct DecodeSettings {
    fmt: DataFormat,
    order: ByteOrder,
    scale: f64,
    offset: f64,
    expected: String,
    tolerance: f64,
    skip: usize,
}

struct App {
    project: Project,
    project_file: Option<PathBuf>,
    dirty: bool,
    last_save: Instant,
    selected: Option<u64>,
    journal: VecDeque<JEntry>,
    journal_open: bool,
    journal_errors_only: bool,
    rt: HashMap<u64, Rt>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    status: String,
    live: Option<Live>,
    interval_s: f64,
    confirm: Option<Confirm>,
    // fenêtres
    scan_open: bool,
    scan_serial: bool,
    scan_busy: bool,
    scan_found: usize,
    scan_new: usize,
    range: String,
    net_framing: Framing,
    net_port: u16,
    net_units: String,
    serial_ports: Vec<String>,
    port_labels: std::collections::HashMap<String, String>,
    serial_sel: Vec<bool>,
    bauds: [bool; 4],
    parities: [bool; 3],
    serial_units: String,
    add_open: bool,
    wiz_step: u8,
    wiz_tests: Option<Vec<WizTest>>,
    wiz_busy: bool,
    add_name: String,
    add_conn: Conn,
    explore: Option<u64>,
    explore_max: u32,
    explore_busy: bool,
    template_name: Option<String>,
    templates_open: bool,
    hex_open: bool,
    hex: String,
    hex_dec: DecodeSettings,
    prefs: Prefs,
    side_open: bool,
    panel_open: bool,
    edit_conn: bool,
    keys_open: bool,
    help_open: bool,
    help: help::HelpState,
    about_open: bool,
    /// Fenêtre « Exporter un rapport » : (appareil, format 0 = CSV, 1 = JSON, 2 = texte).
    report_dlg: Option<(u64, u8)>,
    /// Comparaison avant / après (le temps d'une session, rien n'est enregistré).
    pins: Vec<PinKey>,
    snap: Option<Snap>,
    cmp_open: bool,
    /// Appareils pour lesquels l'écriture est activée (le temps d'une session, coupée à la fermeture du projet).
    write_on: HashSet<u64>,
    write_dlg: Option<WriteDlg>,
    raw_dlg: Option<(u64, usize)>,
    refresh_after_write: Option<u64>,
    /// Incrémenté pour remettre les largeurs de colonnes par défaut.
    width_gen: u32,
}

impl App {
    fn new(start_host: Option<String>, prefs: Prefs) -> Self {
        regbee::prefs::set_lang(prefs.lang);
        let (tx, rx) = channel();
        let ports = list_serial_ports();
        let (project, note) = match Project::autosave_path() {
            Some(p) if p.exists() => match Project::load(&p) {
                Ok(pr) => (pr, tr("Dernier projet rechargé.", "Last project reloaded.").to_string()),
                Err(e) => (Project::default(), format!("{} ({e}) : {}", tr("Sauvegarde automatique illisible", "Unreadable autosave"), tr("liste vide.", "empty list."))),
            },
            _ => (Project::default(), tr("Prêt. Ajoute un appareil ou lance un scan.", "Ready. Add a device or run a scan.").to_string()),
        };
        let mut add_conn = Conn::default();
        if let Some(a) = start_host {
            match a.rsplit_once(':') {
                Some((h, p)) if p.parse::<u16>().is_ok() => {
                    add_conn.host = h.into();
                    add_conn.port = p.parse().unwrap();
                }
                _ => add_conn.host = a,
            }
        }
        add_conn.serial = ports.first().cloned().unwrap_or_default();
        let selected = project.devices.first().map(|d| d.id);
        Self {
            project,
            project_file: None,
            dirty: false,
            last_save: Instant::now(),
            selected,
            journal: VecDeque::new(),
            journal_open: false,
            journal_errors_only: false,
            rt: HashMap::new(),
            tx,
            rx,
            status: note,
            live: None,
            interval_s: 1.0,
            confirm: None,
            scan_open: false,
            scan_serial: false,
            scan_busy: false,
            scan_found: 0,
            scan_new: 0,
            range: "192.168.1.0/24".into(),
            net_framing: Framing::Tcp,
            net_port: 502,
            net_units: "1".into(),
            serial_sel: vec![true; ports.len()],
            serial_ports: ports,
            port_labels: serial_port_labels(),
            bauds: [true, true, false, false],
            parities: [true, true, false],
            serial_units: "1-10".into(),
            add_open: false,
            wiz_step: 1,
            wiz_tests: None,
            wiz_busy: false,
            add_name: String::new(),
            add_conn,
            explore: None,
            explore_max: 300,
            explore_busy: false,
            template_name: None,
            templates_open: false,
            hex_open: false,
            hex: "00 01 00 00 00 07 11 03 04 42 F6 E9 79".into(),
            hex_dec: DecodeSettings { fmt: DataFormat::F32, order: ByteOrder::Abcd, scale: 1.0, offset: 0.0, expected: "123.456".into(), tolerance: 0.001, skip: 0 },
            prefs,
            side_open: true,
            panel_open: false,
            edit_conn: false,
            keys_open: false,
            help_open: false,
            help: Default::default(),
            about_open: false,
            report_dlg: None,
            pins: Vec::new(),
            snap: None,
            cmp_open: false,
            write_on: HashSet::new(),
            write_dlg: None,
            raw_dlg: None,
            refresh_after_write: None,
            width_gen: 0,
        }
    }

    /// Texte français ou anglais selon la langue choisie.
    fn t<'a>(&self, fr: &'a str, en: &'a str) -> &'a str {
        self.prefs.lang.pick(fr, en)
    }

    fn apply_theme(&self, ctx: &egui::Context) {
        ctx.set_theme(match self.prefs.theme {
            Theme::Auto => egui::ThemePreference::System,
            Theme::Light => egui::ThemePreference::Light,
            Theme::Dark => egui::ThemePreference::Dark,
        });
    }

    fn set_prefs(&mut self, ctx: &egui::Context, lang: Lang, theme: Theme) {
        self.prefs.lang = lang;
        self.prefs.theme = theme;
        self.prefs.save();
        self.apply_theme(ctx);
    }

    /// Lecture en direct : démarre ou arrête pour l'appareil sélectionné.
    fn toggle_live(&mut self, ctx: &egui::Context) {
        let Some(id) = self.selected else { return };
        if self.live.as_ref().is_some_and(|l| !l.once && l.dev == id) {
            self.stop_live();
        } else {
            self.start_live(ctx, id, false);
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        // Les raccourcis avec Maj passent avant les autres.
        let k = ctx.input_mut(|i| {
            let keys = i.consume_shortcut(&SC_KEYS);
            let quit = !cfg!(windows) && i.consume_shortcut(&SC_QUIT);
            [i.consume_shortcut(&SC_NEW), i.consume_shortcut(&SC_OPEN), i.consume_shortcut(&SC_SAVE), i.consume_shortcut(&SC_EXPORT), i.consume_shortcut(&SC_READ), i.consume_shortcut(&SC_LIVE), i.consume_shortcut(&SC_SIDE), keys, i.consume_shortcut(&SC_HELP), quit, i.consume_shortcut(&SC_JOURNAL)]
        });
        if k[0] {
            self.add_open = true;
        }
        if k[1] {
            self.open_project();
        }
        if k[2] {
            self.save_project_as();
        }
        if k[3] {
            if let Some(id) = self.selected {
                self.export_report_for(id);
            }
        }
        if k[10] {
            self.journal_open = !self.journal_open;
        }
        if k[4] {
            if let Some(id) = self.selected {
                self.start_live(ctx, id, true);
            }
        }
        if k[5] {
            self.toggle_live(ctx);
        }
        if k[6] {
            self.side_open = !self.side_open;
        }
        if k[7] {
            self.keys_open = true;
        }
        if k[8] {
            self.help_open = true;
            self.help.focus_search = true;
        }
        if k[9] {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn status_of(&self, id: u64) -> Status {
        self.rt.get(&id).and_then(|r| r.status).unwrap_or_else(|| if self.project.device(id).map(|d| d.from_scan).unwrap_or(false) { Status::Detected } else { Status::Unknown })
    }

    fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    fn maybe_save(&mut self, ctx: &egui::Context) {
        if !self.dirty {
            return;
        }
        if self.last_save.elapsed() < Duration::from_secs(1) {
            ctx.request_repaint_after(Duration::from_millis(1100));
            return;
        }
        if let Some(p) = Project::autosave_path() {
            if let Err(e) = self.project.save(&p) {
                self.status = format!("{} : {e}", tr("Sauvegarde automatique impossible", "Autosave failed"));
            }
        }
        self.dirty = false;
        self.last_save = Instant::now();
    }

    // ------------------------------------------------------------ messages des threads
    fn poll(&mut self) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Written(id, steps) => {
                    let ok = steps.iter().all(|s| s.ok);
                    self.status = if ok { tr("Écriture effectuée et vérifiée.", "Write done and verified.").into() } else { tr("Écriture : voir le détail dans la fenêtre (étape en échec).", "Write: see the details in the window (a step failed).").into() };
                    if let Some(d) = self.write_dlg.as_mut().filter(|d| d.dev == id) {
                        d.steps = Some(steps);
                        d.busy = false;
                    }
                    self.refresh_after_write = Some(id);
                }
                Msg::Log(id, ex) => {
                    let dev = self.project.device(id).map(|d| d.name.clone()).unwrap_or_default();
                    if self.journal.len() >= JOURNAL_MAX {
                        self.journal.pop_front();
                    }
                    self.journal.push_back(JEntry { dev, ex });
                }
                Msg::Found(f) => {
                    self.scan_found += 1;
                    match self.project.add_found(&f) {
                        Some(id) => {
                            self.scan_new += 1;
                            self.rt.entry(id).or_default().status = Some(Status::Detected);
                            self.selected.get_or_insert(id);
                            self.mark_dirty();
                        }
                        None => {
                            let conn = Conn::from_found(&f);
                            if let Some(d) = self.project.devices.iter().find(|d| d.conn.same_target(&conn)) {
                                let r = self.rt.entry(d.id).or_default();
                                if r.status != Some(Status::Online) {
                                    r.status = Some(Status::Detected);
                                }
                            }
                        }
                    }
                }
                Msg::WizTested(v) => {
                    self.wiz_busy = false;
                    self.wiz_tests = Some(v);
                }
                Msg::ScanDone(s) => {
                    self.scan_busy = false;
                    self.status = format!("{s} {} {}, {} {}.", self.scan_found, tr("appareil(s) trouvé(s)", "device(s) found"), self.scan_new, tr("nouveau(x)", "new"));
                }
                Msg::Ping(id, r) => {
                    let rt = self.rt.entry(id).or_default();
                    match r {
                        Ok(ms) => {
                            rt.status = Some(Status::Online);
                            rt.error = None;
                            rt.diag.ping_ms = Some(ms);
                        }
                        Err(e) => {
                            rt.status = Some(Status::Offline);
                            rt.diag.last_error = Some((e.clone(), Instant::now()));
                            rt.error = Some(e);
                            rt.diag.ping_ms = None;
                        }
                    }
                }
                Msg::Live(id, r) => {
                    let n_rows = self.project.device(id).map(|d| d.table.len()).unwrap_or(0);
                    let rt = self.rt.entry(id).or_default();
                    rt.last = Some(Instant::now());
                    match r {
                        Ok(data) => {
                            let d = &mut rt.diag;
                            d.cycles += 1;
                            if data.connect_ms.is_some() {
                                d.connects += 1;
                                d.connect_ms = data.connect_ms;
                            }
                            for r in &data.results {
                                if r.detail.starts_with("lecture impossible") || r.detail.starts_with("read failed") {
                                    d.requests += 1;
                                    if r.detail.contains("délai dépassé") || r.detail.contains("timeout") {
                                        d.timeouts += 1;
                                        d.push(false);
                                    } else if r.detail.contains("exception") {
                                        d.exceptions += 1;
                                        d.push(true);
                                    } else {
                                        d.other += 1;
                                        d.push(false);
                                    }
                                    d.last_error = Some((r.detail.trim_start_matches("lecture impossible : ").trim_start_matches("read failed : ").to_string(), Instant::now()));
                                } else if !r.raw.is_empty() {
                                    d.requests += 1;
                                    d.ok += 1;
                                    d.push(true);
                                }
                            }
                            let n = data.results.len();
                            d.last_cycle_ms = data.cycle_ms;
                            d.last_rows = n;
                            if n > 0 {
                                let avg = data.cycle_ms / n as f64;
                                d.last_avg_ms = avg;
                                d.max_avg_ms = d.max_avg_ms.max(avg);
                                d.sum_avg_ms += avg;
                                d.n_avg += 1;
                            }
                            if data.results.is_empty() || data.results.iter().any(responded) {
                                rt.status = Some(Status::Online);
                                rt.error = None;
                            } else {
                                rt.status = Some(Status::Offline);
                                rt.error = Some(tr("aucune ligne n'a obtenu de réponse", "no row got an answer").into());
                            }
                            if data.results.len() == n_rows {
                                rt.results = data.results;
                            }
                        }
                        Err(e) => {
                            rt.status = Some(Status::Offline);
                            rt.diag.conn_errors += 1;
                            rt.diag.last_error = Some((e.clone(), Instant::now()));
                            rt.error = Some(e);
                            rt.results.clear();
                        }
                    }
                }
                Msg::LiveStopped(id) => {
                    if self.live.as_ref().map(|l| l.dev == id && l.once).unwrap_or(false) {
                        self.live = None;
                    }
                }
                Msg::Explored(id, r) => {
                    self.explore_busy = false;
                    match r {
                        Ok(rows) => {
                            let total = rows.len();
                            let added = self.append_rows(id, rows.into_iter().take(MAX_EXPLORE_ROWS).collect());
                            self.status = format!("{} : {added} {}{}.", tr("Exploration terminée", "Exploration finished"), tr("ligne(s) ajoutée(s)", "row(s) added"), if total > MAX_EXPLORE_ROWS { format!(" ({} {MAX_EXPLORE_ROWS}, {total} {})", tr("limité à", "limited to"), tr("trouvées", "found")) } else { String::new() });
                            self.explore = None;
                        }
                        Err(e) => self.status = format!("{} : {e}", tr("Exploration impossible", "Exploration failed")),
                    }
                }
            }
        }
    }

    /// Ajoute des lignes à la table (en ignorant celles déjà présentes : même zone + même adresse).
    fn append_rows(&mut self, id: u64, rows: Vec<Check>) -> usize {
        let mut added = 0;
        if let Some(d) = self.project.device_mut(id) {
            for r in rows {
                if !d.table.iter().any(|c| c.zone == r.zone && c.address == r.address) {
                    d.table.push(r);
                    added += 1;
                }
            }
        }
        if added > 0 {
            self.sync_live();
            self.mark_dirty();
        }
        added
    }

    fn sync_live(&self) {
        if let Some(l) = &self.live {
            if let Some(d) = self.project.device(l.dev) {
                *l.checks.lock().unwrap() = d.table.clone();
            }
        }
    }

    // ------------------------------------------------------------ actions
    fn start_live(&mut self, ctx: &egui::Context, id: u64, once: bool) {
        self.stop_live();
        let Some(d) = self.project.device(id) else { return };
        let (conn, table) = (d.conn.clone(), d.table.clone());
        let l = Live { dev: id, once, stop: Arc::new(AtomicBool::new(false)), checks: Arc::new(Mutex::new(table)), interval_ms: Arc::new(AtomicU64::new((self.interval_s * 1000.0) as u64)) };
        let (c, i, s) = (l.checks.clone(), l.interval_ms.clone(), l.stop.clone());
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || live_loop(conn, id, (c, i, s), once, tx, ctx));
        self.live = Some(l);
    }

    fn stop_live(&mut self) {
        if let Some(l) = self.live.take() {
            l.stop.store(true, Ordering::Relaxed);
        }
    }

    fn ping_all(&mut self, ctx: &egui::Context) {
        let devs: Vec<(u64, Conn)> = self.project.devices.iter().map(|d| (d.id, d.conn.clone())).collect();
        let (serial, net): (Vec<_>, Vec<_>) = devs.into_iter().partition(|(_, c)| c.link == Link::Serial);
        for (id, c) in net {
            let (tx, ctx) = (self.tx.clone(), ctx.clone());
            std::thread::spawn(move || {
                let _ = tx.send(Msg::Ping(id, c.ping()));
                ctx.request_repaint();
            });
        }
        if !serial.is_empty() {
            let (tx, ctx) = (self.tx.clone(), ctx.clone());
            // Un seul fil pour la liaison série : deux ouvertures simultanées du même port échoueraient.
            std::thread::spawn(move || {
                for (id, c) in serial {
                    let _ = tx.send(Msg::Ping(id, c.ping()));
                    ctx.request_repaint();
                }
            });
        }
        self.status = tr("Vérification des appareils…", "Checking the devices…").into();
    }

    fn start_explore(&mut self, ctx: &egui::Context, id: u64) {
        let Some(d) = self.project.device(id) else { return };
        let (conn, max) = (d.conn.clone(), self.explore_max);
        self.explore_busy = true;
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let tx2 = tx.clone();
            let ctx2 = ctx.clone();
            let r = conn.connect().map(|mut c| {
                attach_log(&mut c, id, &tx2, &ctx2);
                let opt = ProbeOptions { max_address: max, delay: Duration::ZERO, zones: Zone::ALL.to_vec(), allow_write: false, granularity: 1 };
                rows_from_report(&probe(&mut c, &conn.label(), &opt, &mut |_| {}))
            });
            let _ = tx.send(Msg::Explored(id, r));
            ctx.request_repaint();
        });
    }

    fn start_scan(&mut self, ctx: &egui::Context) {
        self.scan_found = 0;
        self.scan_new = 0;
        self.scan_busy = true;
        let (tx, ctx2) = (self.tx.clone(), ctx.clone());
        if !self.scan_serial {
            let (range, units, framing, port) = (self.range.clone(), self.net_units.clone(), self.net_framing, self.net_port);
            self.status = tr("Scan réseau en cours…", "Network scan running…").into();
            std::thread::spawn(move || {
                let r = (|| -> Result<usize, String> {
                    let hosts = parse_hosts(&range).map_err(|e| e.to_string())?;
                    let units = parse_u8_list(&units).map_err(|e| e.to_string())?;
                    let opt = TcpScanOptions { port, units, framing, timeout: Duration::from_millis(500), threads: 64 };
                    let n = hosts.len();
                    let (tx2, c2) = (tx.clone(), ctx2.clone());
                    scan_tcp(hosts, &opt, &move |f| {
                        let _ = tx2.send(Msg::Found(f.clone()));
                        c2.request_repaint();
                    });
                    Ok(n)
                })();
                let _ = tx.send(Msg::ScanDone(match r {
                    Ok(n) => format!("{} ({n} {}).", tr("Scan terminé", "Scan finished"), tr("adresse(s) IP testée(s)", "IP address(es) tested")),
                    Err(e) => format!("{} : {e}.", tr("Scan impossible", "Scan failed")),
                }));
                ctx2.request_repaint();
            });
        } else {
            let ports: Vec<String> = self.serial_ports.iter().zip(&self.serial_sel).filter(|(_, s)| **s).map(|(p, _)| p.clone()).collect();
            let bauds: Vec<u32> = [9600u32, 19200, 38400, 115200].iter().zip(self.bauds).filter(|(_, s)| *s).map(|(b, _)| *b).collect();
            let parities: Vec<ParityArg> = [ParityArg::None, ParityArg::Even, ParityArg::Odd].iter().zip(self.parities).filter(|(_, s)| *s).map(|(p, _)| *p).collect();
            let units = self.serial_units.clone();
            self.status = tr("Scan série en cours (peut durer plusieurs minutes)…", "Serial scan running (may take several minutes)…").into();
            std::thread::spawn(move || {
                let msg = match parse_u8_list(&units) {
                    Ok(u) if !ports.is_empty() && !bauds.is_empty() && !parities.is_empty() => {
                        let opt = SerialScanOptions { bauds, parities, stop_bits: vec![1], units: u, timeout: Duration::from_millis(200) };
                        let (tx2, c2) = (tx.clone(), ctx2.clone());
                        scan_serial(ports, &opt, &move |f| {
                            let _ = tx2.send(Msg::Found(f.clone()));
                            c2.request_repaint();
                        });
                        tr("Scan série terminé.", "Serial scan finished.").to_string()
                    }
                    Ok(_) => tr("Scan impossible : coche au moins un port, une vitesse et une parité.", "Scan failed: tick at least one port, one speed and one parity.").to_string(),
                    Err(e) => format!("{} : {e}.", tr("Scan impossible", "Scan failed")),
                };
                let _ = tx.send(Msg::ScanDone(msg));
                ctx2.request_repaint();
            });
        }
    }

    fn open_project(&mut self) {
        let Some(path) = rfd::FileDialog::new().add_filter(tr("Projet regbee", "Regbee project"), &["json"]).pick_file() else { return };
        match Project::load(&path) {
            Ok(p) => {
                self.stop_live();
                self.write_on.clear();
                self.write_dlg = None;
                self.selected = p.devices.first().map(|d| d.id);
                self.project = p;
                self.rt.clear();
                self.project_file = Some(path.clone());
                self.mark_dirty();
                self.status = format!("{} : {}", tr("Projet ouvert", "Project opened"), path.display());
            }
            Err(e) => self.status = format!("{} : {e}", tr("Ouverture impossible", "Cannot open")),
        }
    }

    fn save_project_as(&mut self) {
        let Some(path) = rfd::FileDialog::new().add_filter(tr("Projet regbee", "Regbee project"), &["json"]).set_file_name("projet-modbus.json").save_file() else { return };
        self.status = match self.project.save(&path) {
            Ok(()) => {
                self.project_file = Some(path.clone());
                format!("{} : {}", tr("Projet enregistré", "Project saved"), path.display())
            }
            Err(e) => format!("{} : {e}", tr("Enregistrement impossible", "Cannot save")),
        };
    }

    fn import_csv_for(&mut self, id: u64) {
        let Some(path) = rfd::FileDialog::new().add_filter("Table (CSV)", &["csv", "txt", "tsv"]).pick_file() else { return };
        let text = match std::fs::read(&path) {
            Ok(b) => String::from_utf8(b.clone()).unwrap_or_else(|_| b.iter().map(|&c| c as char).collect()), // latin-1 (Excel français)
            Err(e) => {
                self.status = format!("{} : {e}", tr("Lecture impossible", "Cannot read"));
                return;
            }
        };
        match import_csv(&text) {
            Ok(rows) => {
                let n = rows.len();
                let added = self.append_rows(id, rows);
                self.status = format!("{} : {added} {}{}.", tr("Import CSV", "CSV import"), tr("ligne(s) ajoutée(s)", "row(s) added"), if added < n { format!(", {} {}", n - added, tr("ignorée(s) (adresse déjà présente)", "skipped (address already present)")) } else { String::new() });
            }
            Err(e) => self.status = format!("{} : {e}", tr("Import CSV impossible", "CSV import failed")),
        }
    }

    fn export_report_for(&mut self, id: u64) {
        self.report_dlg = Some((id, 0));
    }

    /// Écrit le rapport dans le format choisi ; l'extension du fichier est celle du format.
    fn save_report(&mut self, id: u64, fmt: u8) {
        let Some(d) = self.project.device(id) else { return };
        let results = self.rt.get(&id).map(|r| r.results.clone()).unwrap_or_default();
        let rep = report::build(d, &results, std::time::SystemTime::now());
        let (ext, label) = [("csv", "CSV"), ("json", "JSON"), ("txt", "Texte")][fmt as usize];
        let name = format!("{}-rapport.{ext}", d.name.replace(['/', '\\', ':', ' '], "_"));
        let Some(path) = rfd::FileDialog::new().add_filter(label, &[ext]).set_file_name(name).save_file() else { return };
        let path = path.with_extension(ext);
        let body = match fmt {
            1 => rep.to_json(),
            2 => rep.to_text(),
            _ => rep.to_csv(),
        };
        self.status = match std::fs::write(&path, body) {
            Ok(()) => format!("{} : {}", tr("Rapport exporté", "Report exported"), path.display()),
            Err(e) => format!("{} : {e}", tr("Export impossible", "Export failed")),
        };
    }

    /// Valeur affichée la plus récente d'une ligne (si la dernière lecture a réussi).
    fn current_value(&self, key: &PinKey) -> Option<String> {
        let d = self.project.device(key.0)?;
        let i = d.table.iter().position(|c| c.zone == key.1 && c.address == key.2)?;
        let r = self.rt.get(&key.0)?.results.get(i)?;
        if r.ok { r.value.clone() } else { None }
    }

    fn row_name(&self, key: &PinKey) -> Option<(String, String, String)> {
        let d = self.project.device(key.0)?;
        let c = d.table.iter().find(|c| c.zone == key.1 && c.address == key.2)?;
        Some((d.name.clone(), c.name.clone(), c.unit.clone()))
    }

    fn freeze(&mut self) {
        let vals: HashMap<PinKey, String> = self.pins.iter().filter_map(|k| self.current_value(k).map(|v| (k.clone(), v))).collect();
        self.status = format!("{} : {} {}", tr("Valeurs figées", "Values frozen"), vals.len(), tr("ligne(s)", "row(s)"));
        self.snap = Some(Snap { at: std::time::SystemTime::now(), vals });
    }

    /// Relit, l'un après l'autre, les appareils qui ont des lignes épinglées.
    fn read_pinned_now(&mut self, ctx: &egui::Context) {
        let mut ids: Vec<u64> = Vec::new();
        for k in &self.pins {
            if !ids.contains(&k.0) {
                ids.push(k.0);
            }
        }
        self.stop_live();
        let jobs: Vec<(u64, Conn, Vec<Check>)> = ids.iter().filter_map(|id| self.project.device(*id).map(|d| (*id, d.conn.clone(), d.table.clone()))).collect();
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            for (id, conn, table) in jobs {
                let l = (Arc::new(Mutex::new(table)), Arc::new(AtomicU64::new(1000)), Arc::new(AtomicBool::new(false)));
                live_loop(conn, id, l, true, tx.clone(), ctx.clone());
            }
        });
    }

    fn compare_window(&mut self, ctx: &egui::Context) {
        if !self.cmp_open {
            return;
        }
        let lang = self.prefs.lang;
        let t = |fr: &'static str, en: &'static str| lang.pick(fr, en);
        let mut open = true;
        let (mut do_freeze, mut do_read, mut do_clear_pins, mut do_clear_snap) = (false, false, false, false);
        let rows: Vec<(String, String, String, String, String, String, bool)> = self
            .pins
            .iter()
            .filter_map(|k| {
                let (dev, name, unit) = self.row_name(k)?;
                let now = self.current_value(k);
                let before = self.snap.as_ref().and_then(|s| s.vals.get(k).cloned());
                let (delta, ch) = match (&before, &now) {
                    (Some(b), Some(n)) if compare::changed(b, n) => {
                        let d = compare::delta(b, n);
                        let txt = match d {
                            Some(d) => format!("{}{}", compare::fmt_signed(d.abs), d.pct.map(|p| format!(" ({} %)", compare::fmt_signed((p * 10.0).round() / 10.0))).unwrap_or_default()),
                            None => "≠".into(),
                        };
                        (txt, true)
                    }
                    (Some(_), Some(_)) => ("0".into(), false),
                    _ => ("—".into(), false),
                };
                Some((dev, name, unit, before.unwrap_or_else(|| "—".into()), now.unwrap_or_else(|| "—".into()), delta, ch))
            })
            .collect();
        let n_changed = rows.iter().filter(|r| r.6).count();
        let info = match &self.snap {
            Some(s) => format!("{} {} UTC · {} {}", t("Valeurs figées à", "Values frozen at"), &report::utc_string(s.at)[11..], n_changed, t("ligne(s) ont changé", "row(s) changed")),
            None => t("Aucun point figé : épingle des lignes (★ dans la table), puis « Figer ».", "No frozen point: pin some rows (★ in the table), then press “Freeze”.").to_string(),
        };
        egui::Window::new(t("Comparer avant / après", "Compare before / after")).open(&mut open).default_width(620.0).show(ctx, |ui| {
            ui.label(RichText::new(info).color(grey()));
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                do_freeze = ui.add_enabled(!self.pins.is_empty(), egui::Button::new(t("Figer les valeurs", "Freeze the values"))).clicked();
                do_read = ui.add_enabled(!self.pins.is_empty(), egui::Button::new(t("Lire maintenant les appareils concernés", "Read the devices involved now"))).clicked();
                do_clear_snap = ui.add_enabled(self.snap.is_some(), egui::Button::new(t("✕ Effacer le point figé", "✕ Clear the frozen point"))).clicked();
                do_clear_pins = ui.add_enabled(!self.pins.is_empty(), egui::Button::new(t("Vider la sélection", "Clear selection"))).clicked();
            });
            ui.collapsing(t("+ Ajouter des lignes", "+ Add rows"), |ui| {
                ui.label(RichText::new(t("Coche les lignes à comparer, sur un ou plusieurs appareils.", "Tick the rows to compare, on one or several devices.")).small().color(grey()));
                egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                    for d in &self.project.devices {
                        ui.collapsing(d.name.clone(), |ui| {
                            for c in &d.table {
                                let key = (d.id, c.zone.clone(), c.address);
                                let mut on = self.pins.contains(&key);
                                if ui.checkbox(&mut on, &c.name).changed() {
                                    if on {
                                        self.pins.push(key);
                                    } else {
                                        self.pins.retain(|k| *k != key);
                                    }
                                }
                            }
                        });
                    }
                });
            });
            ui.separator();
            if rows.is_empty() {
                ui.label(RichText::new(t("Rien à comparer. Utilise « + Ajouter des lignes » ou ☆ dans la table (modes Expert / Personnalisé).", "Nothing to compare. Use “+ Add rows” or ☆ in the table (Expert / Custom modes).")).color(grey()));
            } else {
                egui::Grid::new("cmp_grid").num_columns(5).striped(true).spacing([18.0, 6.0]).show(ui, |ui| {
                    for h in [t("Appareil", "Device"), t("Ligne", "Row"), t("Avant", "Before"), t("Maintenant", "Now"), t("Écart", "Change")] {
                        ui.label(RichText::new(h).strong());
                    }
                    ui.end_row();
                    for (dev, name, unit, before, now, delta, ch) in &rows {
                        ui.label(dev);
                        ui.label(name);
                        ui.label(RichText::new(before).monospace());
                        ui.label(RichText::new(format!("{now} {unit}")).monospace().strong());
                        let txt = RichText::new(delta).monospace().strong();
                        ui.label(if *ch { txt.color(orange()) } else { txt });
                        ui.end_row();
                    }
                });
            }
        });
        if do_freeze {
            self.freeze();
        }
        if do_read {
            self.read_pinned_now(ctx);
        }
        if do_clear_snap {
            self.snap = None;
        }
        if do_clear_pins {
            self.pins.clear();
        }
        self.cmp_open = open;
    }

    /// Tableau des lectures d'une ligne : registres bruts et toutes leurs interprétations.
    fn raw_window(&mut self, ctx: &egui::Context) {
        let Some((dev_id, row)) = self.raw_dlg else { return };
        let Some(chk) = self.project.device(dev_id).and_then(|d| d.table.get(row)).cloned() else {
            self.raw_dlg = None;
            return;
        };
        let regs: Vec<u16> = self.rt.get(&dev_id).and_then(|r| r.results.get(row)).map(|r| r.raw.clone()).unwrap_or_default();
        let pal = style::pal();
        let mut open = true;
        let mut apply: Option<(DataFormat, ByteOrder)> = None;
        egui::Window::new(format!("{} « {} »", tr("Lectures de la ligne", "Readings of row"), chk.name)).open(&mut open).default_width(640.0).show(ctx, |ui| {
            if regs.is_empty() {
                ui.label(RichText::new(tr("Pas encore de lecture pour cette ligne : lance « Lire une fois » ou « Vue en direct ».", "No reading yet for this row: use “Read once” or “Live view”.")).color(grey()));
                return;
            }
            ui.label(RichText::new(tr("Clique sur une valeur pour l'appliquer à la ligne (format et ordre des octets). La valeur actuellement utilisée est en bleu.", "Click a value to apply it to the row (format and byte order). The value currently in use is in blue.")).small().color(grey()));
            ui.add_space(6.0);
            // ---- registres bruts
            ui.label(RichText::new(tr("Registres bruts", "Raw registers")).family(style::semibold()));
            egui::Grid::new(("raw_regs", dev_id, row)).num_columns(4).spacing([18.0, 3.0]).show(ui, |ui| {
                for h in [tr("Registre", "Register"), "Hex", tr("Décimal", "Decimal"), tr("Binaire", "Binary")] {
                    ui.label(RichText::new(h).small().family(style::semibold()).color(grey()));
                }
                ui.end_row();
                for (k, w) in regs.iter().enumerate() {
                    ui.label(RichText::new(format!("{}", chk.address as usize + k)).monospace().color(grey()));
                    ui.label(RichText::new(format!("{w:04X}")).monospace());
                    ui.label(RichText::new(format!("{w}")).monospace());
                    ui.label(RichText::new(format!("{:04b} {:04b} {:04b} {:04b}", w >> 12, (w >> 8) & 15, (w >> 4) & 15, w & 15)).monospace().color(grey()));
                    ui.end_row();
                }
            });
            let cell = |ui: &mut egui::Ui, fmt: DataFormat, ord: ByteOrder, regs: &[u16], apply: &mut Option<(DataFormat, ByteOrder)>| {
                let txt = match decode(regs, fmt, ord) {
                    Ok(v) => v.to_string(),
                    Err(_) => "—".to_string(),
                };
                let used = fmt == chk.format && (ord == chk.order || fmt.regs().is_some_and(|n| n == 1) && false);
                let mut b = egui::Button::new(RichText::new(txt).monospace().color(if used { pal.on_accent } else { pal.ink })).min_size(egui::vec2(110.0, 0.0));
                if used {
                    b = b.fill(pal.accent).stroke(egui::Stroke::new(1.0, pal.accent));
                }
                if ui.add(b).on_hover_text(tr("Utiliser ce format pour la ligne", "Use this format for the row")).clicked() {
                    *apply = Some((fmt, ord));
                }
            };
            // ---- 16 bits
            ui.add_space(8.0);
            ui.label(RichText::new(tr("Lecture sur 16 bits (le registre n° 1)", "16-bit reading (register no. 1)")).family(style::semibold()));
            egui::Grid::new(("raw16", dev_id, row)).num_columns(3).spacing([10.0, 4.0]).show(ui, |ui| {
                ui.label(RichText::new(tr("Ordre", "Order")).small().family(style::semibold()).color(grey()));
                ui.label(RichText::new("UInt16").small().family(style::semibold()).color(grey()));
                ui.label(RichText::new("Int16").small().family(style::semibold()).color(grey()));
                ui.end_row();
                for (ord, name) in [(ByteOrder::Abcd, "AB · Big-endian"), (ByteOrder::Badc, "BA · Little-endian")] {
                    ui.label(name);
                    cell(ui, DataFormat::U16, ord, &regs, &mut apply);
                    cell(ui, DataFormat::I16, ord, &regs, &mut apply);
                    ui.end_row();
                }
            });
            // ---- 32 bits
            if regs.len() >= 2 {
                ui.add_space(8.0);
                ui.label(RichText::new(tr("Lecture sur 32 bits (registres 1 et 2)", "32-bit reading (registers 1 and 2)")).family(style::semibold()));
                egui::Grid::new(("raw32", dev_id, row)).num_columns(4).spacing([10.0, 4.0]).show(ui, |ui| {
                    ui.label(RichText::new(tr("Ordre", "Order")).small().family(style::semibold()).color(grey()));
                    for h in ["Float32", "UInt32", "Int32"] {
                        ui.label(RichText::new(h).small().family(style::semibold()).color(grey()));
                    }
                    ui.end_row();
                    for ord in ByteOrder::ALL {
                        ui.label(ord.label());
                        cell(ui, DataFormat::F32, ord, &regs, &mut apply);
                        cell(ui, DataFormat::U32, ord, &regs, &mut apply);
                        cell(ui, DataFormat::I32, ord, &regs, &mut apply);
                        ui.end_row();
                    }
                });
            }
            // ---- 64 bits
            if regs.len() >= 4 {
                ui.add_space(8.0);
                ui.label(RichText::new(tr("Lecture sur 64 bits (registres 1 à 4)", "64-bit reading (registers 1 to 4)")).family(style::semibold()));
                egui::Grid::new(("raw64", dev_id, row)).num_columns(4).spacing([10.0, 4.0]).show(ui, |ui| {
                    ui.label(RichText::new(tr("Ordre", "Order")).small().family(style::semibold()).color(grey()));
                    for h in ["Float64", "UInt64", "Int64"] {
                        ui.label(RichText::new(h).small().family(style::semibold()).color(grey()));
                    }
                    ui.end_row();
                    for ord in ByteOrder::ALL {
                        ui.label(ord.label());
                        cell(ui, DataFormat::F64, ord, &regs, &mut apply);
                        cell(ui, DataFormat::U64, ord, &regs, &mut apply);
                        cell(ui, DataFormat::I64, ord, &regs, &mut apply);
                        ui.end_row();
                    }
                });
            } else if regs.len() < 2 {
                ui.add_space(4.0);
                ui.label(RichText::new(tr("Un seul registre lu : lis 2 ou 4 registres pour voir les lectures sur 32 et 64 bits.", "Only one register read: read 2 or 4 registers to see the 32- and 64-bit readings.")).small().color(grey()));
            }
            // ---- ASCII
            ui.add_space(8.0);
            let ascii: String = regs.iter().flat_map(|w| w.to_be_bytes()).map(|b| if (0x20..0x7F).contains(&b) { b as char } else { '·' }).collect();
            ui.horizontal(|ui| {
                ui.label(RichText::new("ASCII").family(style::semibold()));
                ui.label(RichText::new(ascii).monospace());
            });
        });
        if let Some((f, o)) = apply {
            if let Some(c) = self.project.device_mut(dev_id).and_then(|d| d.table.get_mut(row)) {
                c.format = f;
                c.order = o;
                if f.regs().is_some() {
                    c.count = None;
                }
            }
            self.mark_dirty();
            self.sync_live();
            self.status = format!("{} « {} » : {}, {}", tr("Ligne", "Row"), chk.name, f.label(), o.label());
        }
        if !open {
            self.raw_dlg = None;
        }
    }

    fn write_window(&mut self, ctx: &egui::Context) {
        let Some(mut dlg) = self.write_dlg.take() else { return };
        let Some(dev) = self.project.device(dlg.dev).cloned() else { return };
        let lang = self.prefs.lang;
        let t = |fr: &'static str, en: &'static str| lang.pick(fr, en);
        let red = red();
        let on = self.write_on.contains(&dev.id);
        let (mut open, mut enable, mut do_write) = (true, false, false);
        let title = if dlg.check.is_some() { t("Écrire une valeur", "Write a value") } else { t("Activer l'écriture", "Enable writing") };
        let current = dlg.check.as_ref().and_then(|c| {
            let i = dev.table.iter().position(|x| x.zone == c.zone && x.address == c.address)?;
            let r = self.rt.get(&dev.id)?.results.get(i)?;
            if r.ok { r.value.clone() } else { None }
        });
        let plan = dlg.check.as_ref().map(|c| wr::plan(c, &dlg.text));
        egui::Window::new(title).open(&mut open).collapsible(false).resizable(false).show(ctx, |ui| {
            if let Some(c) = &dlg.check {
                ui.label(RichText::new(format!("{} · {} {}", c.name, c.zone, c.address)).strong());
                ui.label(format!("{} : {}  ·  {} : {}", t("Appareil", "Device"), dev.name, t("valeur actuelle", "current value"), current.clone().unwrap_or_else(|| "—".into())));
                ui.add_space(6.0);
            }
            if !on {
                ui.label(RichText::new(format!("{} « {} ». {}", t("⚠ L'écriture est désactivée pour", "⚠ Writing is disabled for"), dev.name, t("Écrire peut modifier le fonctionnement de l'équipement, voire arrêter un procédé : ne jamais utiliser sur un équipement en production.", "Writing can change how the equipment works, even stop a process: never use on production equipment."))).color(red));
                ui.add_space(4.0);
                ui.label(format!("{} {WRITE_WORD}. {}", t("Pour l'activer, tape le mot", "To enable it, type the word"), t("Ensuite un clic sur ✎ suffit pour écrire sur cet appareil, jusqu'à ce que tu désactives l'écriture (elle est aussi coupée à la fermeture du projet).", "After that, one click on ✎ is enough to write to this device, until you disable writing (it is also switched off when the project closes).")));
                let gr = ui.add(egui::TextEdit::singleline(&mut dlg.gate).hint_text(WRITE_WORD).desired_width(200.0));
                if dlg.gate.is_empty() {
                    gr.request_focus();
                }
                let ok = dlg.gate.trim().eq_ignore_ascii_case(WRITE_WORD);
                let mut b = egui::Button::new(RichText::new(t("Activer l'écriture pour cet appareil", "Enable writing for this device")).color(if ok { Color32::WHITE } else { grey() }));
                if ok {
                    b = b.fill(red);
                }
                enable = ui.add_enabled(ok, b).clicked();
                return;
            }
            let Some(c) = dlg.check.clone() else { return };
            if dlg.steps.is_none() {
                ui.horizontal(|ui| {
                    ui.label(t("Valeur à écrire :", "Value to write:"));
                    let r = ui.add(egui::TextEdit::singleline(&mut dlg.text).desired_width(140.0));
                    if !c.unit.is_empty() {
                        ui.label(&c.unit);
                    }
                    if dlg.text.is_empty() {
                        r.request_focus();
                    }
                });
                ui.add_space(4.0);
                match plan.as_ref() {
                    Some(Ok(p)) => {
                        egui::Grid::new("wr_info").num_columns(2).spacing([14.0, 3.0]).show(ui, |ui| {
                            ui.label(t("Valeur brute", "Raw value"));
                            ui.label(RichText::new(if c.zone == "coil" { (p.bit as u8).to_string() } else { p.raw.to_string() }).monospace());
                            ui.end_row();
                            if !p.regs.is_empty() {
                                ui.label(t("Registres (hexa)", "Registers (hex)"));
                                ui.label(RichText::new(p.regs.iter().map(|w| format!("{w:04X}")).collect::<Vec<_>>().join(" ")).monospace());
                                ui.end_row();
                            }
                            ui.label(t("Valeur affichée après", "Displayed value after"));
                            ui.label(RichText::new(format!("{} {}", wr::shown_after(&c, p), c.unit)).monospace());
                            ui.end_row();
                            ui.label(t("Fonction", "Function"));
                            ui.label(p.fc_name());
                            ui.end_row();
                            ui.label(t("Trame envoyée", "Frame sent"));
                            ui.label(RichText::new(format!("u{} {}", dev.conn.unit, hex(&p.pdu()))).monospace());
                            ui.end_row();
                        });
                        for n in &p.notes {
                            ui.label(RichText::new(format!("⚠ {n}")).color(orange()));
                        }
                        if dev.conn.link == Link::Serial && dev.conn.unit == 0 {
                            ui.label(RichText::new(t("⚠ Esclave 0 = diffusion (broadcast) : aucune réponse ne reviendra.", "⚠ Slave 0 = broadcast: no answer will come back.")).color(orange()));
                        }
                    }
                    Some(Err(e)) if !dlg.text.trim().is_empty() => {
                        ui.label(RichText::new(e).color(red));
                    }
                    _ => {}
                }
                ui.add_space(4.0);
                ui.checkbox(&mut dlg.verify, t("Relire pour vérifier", "Read back to check"));
                ui.checkbox(&mut dlg.reversible, t("Test réversible (écrit, vérifie, puis remet l'ancienne valeur)", "Reversible test (writes, checks, then restores the old value)"));
                ui.add_space(6.0);
                let ready = matches!(plan, Some(Ok(_))) && !dlg.busy;
                let label = format!("{} {} {} « {} »", t("Écrire", "Write"), if dlg.text.trim().is_empty() { "…" } else { dlg.text.trim() }, t("dans", "in"), c.name);
                let mut b = egui::Button::new(RichText::new(label).color(if ready { Color32::WHITE } else { grey() }));
                if ready {
                    b = b.fill(red);
                }
                if ui.add_enabled(ready, b).on_hover_text(format!("{} {} {} « {} »", t("Je confirme : écrire", "I confirm: write"), dlg.text.trim(), t("sur", "on"), dev.name)).clicked() {
                    do_write = true;
                }
                if dlg.busy {
                    ui.label(RichText::new(t("Écriture en cours…", "Writing…")).color(grey()));
                }
            } else if let Some(steps) = &dlg.steps {
                for s in steps {
                    ui.label(RichText::new(format!("{} {}", if s.ok { "✔" } else { "✘" }, s.text)).color(if s.ok { green() } else { red }));
                }
                ui.add_space(6.0);
                if ui.button(t("Écrire une autre valeur", "Write another value")).clicked() {
                    dlg.steps = None;
                    dlg.text.clear();
                }
            }
        });
        if enable {
            self.write_on.insert(dev.id);
            self.status = format!("{} « {} » : {}", tr("Écriture ACTIVÉE pour", "Writing ENABLED for"), dev.name, tr("confirmation demandée à chaque écriture", "every write asks for confirmation"));
            // simple déverrouillage : on referme ; depuis une ligne : on enchaîne sur la saisie
            if dlg.check.is_none() {
                open = false;
            }
        }
        if do_write {
            if let (Some(c), Some(Ok(p))) = (dlg.check.clone(), plan) {
                dlg.busy = true;
                if dev.conn.link == Link::Serial {
                    self.stop_live(); // un port série ne s'ouvre qu'une fois
                }
                let (conn, id, verify, reversible) = (dev.conn.clone(), dev.id, dlg.verify, dlg.reversible);
                let (tx, ctx2) = (self.tx.clone(), ctx.clone());
                std::thread::spawn(move || {
                    let steps = match conn.connect() {
                        Ok(mut cl) => {
                            attach_log(&mut cl, id, &tx, &ctx2);
                            wr::execute(&mut cl, &c, &p, verify, reversible)
                        }
                        Err(e) => vec![wr::Step { text: format!("{} : {e}", tr("Connexion impossible", "Connection failed")), ok: false }],
                    };
                    let _ = tx.send(Msg::Written(id, steps));
                    ctx2.request_repaint();
                });
            }
        }
        if open {
            self.write_dlg = Some(dlg);
        }
    }

    fn report_window(&mut self, ctx: &egui::Context) {
        let Some((id, mut fmt)) = self.report_dlg else { return };
        let lang = self.prefs.lang;
        let t = |fr: &'static str, en: &'static str| lang.pick(fr, en);
        let (mut open, mut save) = (true, false);
        egui::Window::new(t("Exporter un rapport", "Export a report")).open(&mut open).collapsible(false).resizable(false).show(ctx, |ui| {
            ui.label(t("Format du fichier :", "File format:"));
            ui.radio_value(&mut fmt, 0, t("CSV (Excel, point-virgule)", "CSV (Excel, semicolon)"));
            ui.radio_value(&mut fmt, 1, t("JSON (traitement automatique)", "JSON (for scripts)"));
            ui.radio_value(&mut fmt, 2, t("Texte lisible", "Readable text"));
            ui.add_space(6.0);
            save = ui.button(t("Enregistrer…", "Save…")).clicked();
        });
        self.report_dlg = if open && !save { Some((id, fmt)) } else { None };
        if save {
            self.save_report(id, fmt);
        }
    }

    fn journal_text(&self) -> String {
        self.journal.iter().filter(|e| !self.journal_errors_only || e.is_err()).map(|e| e.line()).collect::<Vec<_>>().join("\n")
    }

    fn journal_ui(&mut self, ui: &mut egui::Ui) {
        let lang = self.prefs.lang;
        let t = |fr: &'static str, en: &'static str| lang.pick(fr, en);
        ui.horizontal(|ui| {
            ui.label(RichText::new(t("Journal des échanges", "Exchange log")).strong());
            ui.label(RichText::new(format!("({})", self.journal.len())).color(grey()));
            ui.checkbox(&mut self.journal_errors_only, t("Erreurs seulement", "Errors only"));
            if ui.button(t("Vider", "Clear")).clicked() {
                self.journal.clear();
            }
            if ui.button(t("Copier", "Copy")).clicked() {
                let txt = self.journal_text();
                ui.ctx().copy_text(txt);
            }
            if ui.button(t("Enregistrer…", "Save…")).clicked() {
                if let Some(path) = rfd::FileDialog::new().add_filter("Texte", &["txt", "log"]).set_file_name("regbee-journal.txt").save_file() {
                    let header = format!("{}\n{} {}\n\n", tr("Regbee — journal des échanges (heures UTC, trames = unité + PDU Modbus)", "Regbee — exchange log (UTC times, frames = unit + Modbus PDU)"), tr("Exporté le", "Exported on"), report::utc_string(std::time::SystemTime::now()));
                    self.status = match std::fs::write(&path, header + &self.journal_text() + "\n") {
                        Ok(()) => format!("{} : {}", tr("Journal enregistré", "Log saved"), path.display()),
                        Err(e) => format!("{} : {e}", tr("Enregistrement impossible", "Cannot save")),
                    };
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("✕").clicked() {
                    self.journal_open = false;
                }
            });
        });
        ui.separator();
        egui::ScrollArea::both().auto_shrink([false, false]).stick_to_bottom(true).show(ui, |ui| {
            for e in self.journal.iter().filter(|e| !self.journal_errors_only || e.is_err()) {
                let txt = RichText::new(e.line()).monospace().size(12.0);
                ui.add(egui::Label::new(if e.is_err() { txt.color(red()) } else { txt }).extend());
            }
        });
    }

    fn export_csv_for(&mut self, id: u64) {
        let Some(d) = self.project.device(id) else { return };
        let csv = export_csv(&d.table);
        let name = format!("{}.csv", d.name.replace(['/', '\\', ':', ' '], "_"));
        let Some(path) = rfd::FileDialog::new().add_filter("Table (CSV)", &["csv"]).set_file_name(&name).save_file() else { return };
        self.status = match std::fs::write(&path, csv) {
            Ok(()) => format!("{} : {}", tr("Table exportée", "Table exported"), path.display()),
            Err(e) => format!("{} : {e}", tr("Export impossible", "Export failed")),
        };
    }

    // ------------------------------------------------------------ interface
    fn menu_ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let lang = self.prefs.lang;
        let t = |fr: &'static str, en: &'static str| lang.pick(fr, en);
        let item = |ui: &mut egui::Ui, label: &str, sc: Option<&KeyboardShortcut>, enabled: bool| -> bool {
            let mut b = egui::Button::new(label);
            if let Some(sc) = sc {
                b = b.shortcut_text(shortcut_text(&ctx, sc));
            }
            let r = ui.add_enabled(enabled, b).clicked();
            if r {
                ui.close();
            }
            r
        };
        let has_dev = self.selected.is_some();
        egui::MenuBar::new().ui(ui, |ui| {
            style::logo(ui, 20.0);
            ui.label(RichText::new("Regbee").family(style::semibold()).size(14.0));
            ui.add_space(6.0);
            ui.menu_button(t("Fichier", "File"), |ui| {
                if item(ui, t("Nouvel appareil…", "New device…"), Some(&SC_NEW), true) {
                    self.add_open = true;
                }
                if item(ui, t("Scanner le réseau / le port série…", "Scan network / serial port…"), None, true) {
                    self.scan_open = true;
                }
                ui.separator();
                if item(ui, t("Nouveau projet (liste vide)", "New project (empty list)"), None, true) {
                    self.confirm = Some(Confirm::NewProject);
                }
                if item(ui, t("Ouvrir un projet…", "Open a project…"), Some(&SC_OPEN), true) {
                    self.open_project();
                }
                if item(ui, t("Enregistrer le projet sous…", "Save project as…"), Some(&SC_SAVE), true) {
                    self.save_project_as();
                }
                ui.separator();
                if item(ui, t("Exporter un rapport (CSV, JSON, texte)…", "Export a report (CSV, JSON, text)…"), Some(&SC_EXPORT), has_dev) {
                    if let Some(id) = self.selected {
                        self.export_report_for(id);
                    }
                }
                if item(ui, t("Exporter la table de l'appareil (CSV)…", "Export the device table (CSV)…"), None, has_dev) {
                    if let Some(id) = self.selected {
                        self.export_csv_for(id);
                    }
                }
                ui.separator();
                let quit_text = if cfg!(windows) { "Alt+F4".to_string() } else { shortcut_text(&ctx, &SC_QUIT) };
                if ui.add(egui::Button::new(t("Quitter", "Quit")).shortcut_text(quit_text)).clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
            ui.menu_button(t("Édition", "Edit"), |ui| {
                if item(ui, t("Importer une table (CSV)…", "Import a table (CSV)…"), None, has_dev) {
                    if let Some(id) = self.selected {
                        self.import_csv_for(id);
                    }
                }
                if item(ui, t("Supprimer l'appareil sélectionné", "Delete the selected device"), None, has_dev) {
                    if let Some(id) = self.selected {
                        self.confirm = Some(Confirm::DeleteDevice(id));
                    }
                }
            });
            ui.menu_button(t("Affichage", "View"), |ui| {
                let side = self.side_open;
                if ui.add(egui::Button::new(format!("{}{}", if side { "✓ " } else { "   " }, t("Liste des appareils", "Device list"))).shortcut_text(shortcut_text(&ctx, &SC_SIDE))).clicked() {
                    self.side_open = !self.side_open;
                    ui.close();
                }
                ui.separator();
                ui.menu_button(t("Adresses", "Addresses"), |ui| {
                    for (m, fr, en) in [
                        (regbee::address::AddrMode::Auto, "Auto (devine)", "Auto (guess)"),
                        (regbee::address::AddrMode::Decimal, "Décimal", "Decimal"),
                        (regbee::address::AddrMode::Hex, "Hexadécimal (0x…)", "Hexadecimal (0x…)"),
                        (regbee::address::AddrMode::Modicon, "Modicon (40001…)", "Modicon (40001…)"),
                        (regbee::address::AddrMode::Modicon6, "Modicon 6 chiffres (400001…)", "Modicon 6 digits (400001…)"),
                    ] {
                        if ui.selectable_label(self.prefs.addr_mode == m, t(fr, en)).clicked() {
                            self.prefs.addr_mode = m;
                            self.prefs.save();
                            ui.close();
                        }
                    }
                });
                ui.menu_button(t("Mode du tableau", "Table mode"), |ui| {
                    for (m, fr, en) in [(UiMode::Simple, "Simplifié", "Simple"), (UiMode::Expert, "Expert", "Expert"), (UiMode::Custom, "Personnalisé", "Custom")] {
                        if ui.selectable_label(self.prefs.ui_mode == m, t(fr, en)).clicked() {
                            self.prefs.ui_mode = m;
                            self.prefs.save();
                            ui.close();
                        }
                    }
                });
                if ui.selectable_label(self.prefs.hide_empty, t("Masquer les colonnes vides", "Hide empty columns")).clicked() {
                    self.prefs.hide_empty = !self.prefs.hide_empty;
                    self.prefs.save();
                    ui.close();
                }
                if ui.button(t("Réinitialiser la largeur des colonnes", "Reset column widths")).clicked() {
                    self.width_gen += 1;
                    ui.close();
                }
                ui.separator();
                let theme = self.prefs.theme;
                for (th, fr, en) in [(Theme::Auto, "Thème : automatique (système)", "Theme: automatic (system)"), (Theme::Light, "Thème : clair", "Theme: light"), (Theme::Dark, "Thème : sombre", "Theme: dark")] {
                    if ui.selectable_label(theme == th, t(fr, en)).clicked() {
                        self.set_prefs(&ctx, lang, th);
                        ui.close();
                    }
                }
                ui.separator();
                for (l, name) in [(Lang::Fr, "Français"), (Lang::En, "English")] {
                    if ui.selectable_label(lang == l, name).clicked() {
                        self.set_prefs(&ctx, l, theme);
                        ui.close();
                    }
                }
            });
            ui.menu_button(t("Appareil", "Device"), |ui| {
                if item(ui, t(tr("Lire une fois", "Read once"), "Read once"), Some(&SC_READ), has_dev) {
                    if let Some(id) = self.selected {
                        self.start_live(&ctx, id, true);
                    }
                }
                let live_here = self.selected.is_some() && self.live.as_ref().is_some_and(|l| !l.once && Some(l.dev) == self.selected);
                if item(ui, if live_here { t("Arrêter la vue en direct", "Stop the live view") } else { t("Vue en direct", "Live view") }, Some(&SC_LIVE), has_dev) {
                    self.toggle_live(&ctx);
                }
                let w_on = self.selected.is_some_and(|id| self.write_on.contains(&id));
                if item(ui, t("Désactiver l'écriture pour cet appareil", "Disable writing for this device"), None, w_on) {
                    if let Some(id) = self.selected {
                        self.write_on.remove(&id);
                        self.status = tr("Écriture désactivée", "Writing disabled").into();
                    }
                }
                if item(ui, t("Vérifier tous les appareils", "Check all devices"), None, !self.project.devices.is_empty()) {
                    self.ping_all(&ctx);
                }
            });
            ui.menu_button(t("Outils", "Tools"), |ui| {
                let label = format!("{}{}", if self.journal_open { "✓ " } else { "   " }, t("Journal des échanges", "Exchange log"));
                if ui.add(egui::Button::new(label).shortcut_text(shortcut_text(&ctx, &SC_JOURNAL))).clicked() {
                    self.journal_open = !self.journal_open;
                    ui.close();
                }
                if item(ui, t("Comparer avant / après…", "Compare before / after…"), None, true) {
                    self.cmp_open = true;
                }
                if item(ui, t("Vider la sélection de comparaison", "Clear comparison selection"), None, !self.pins.is_empty() || self.snap.is_some()) {
                    self.pins.clear();
                    self.snap = None;
                }
                ui.separator();
                if item(ui, t(tr("Décodeur de trame hexa", "Hex frame decoder"), "Hex frame decoder"), None, true) {
                    self.hex_open = true;
                }
                if item(ui, t("Gérer les modèles de table", "Manage table templates"), None, true) {
                    self.templates_open = true;
                }
            });
            ui.menu_button(t("Aide", "Help"), |ui| {
                let help_text = shortcut_text(&ctx, &SC_HELP);
                if ui.add(egui::Button::new(t("Documentation", "Documentation")).shortcut_text(help_text)).clicked() {
                    self.help_open = true;
                    self.help.focus_search = true;
                    ui.close();
                }
                if item(ui, t("Raccourcis clavier", "Keyboard shortcuts"), Some(&SC_KEYS), true) {
                    self.keys_open = true;
                }
                ui.separator();
                if item(ui, t("À propos de Regbee", "About Regbee"), None, true) {
                    self.about_open = true;
                }
            });
        });
    }

    /// Fenêtres de l'aide (raccourcis, documentation, à propos).
    fn help_windows(&mut self, ctx: &egui::Context) {
        let lang = self.prefs.lang;
        let t = |fr: &'static str, en: &'static str| lang.pick(fr, en);
        if self.keys_open {
            let mut open = true;
            egui::Window::new(t("Raccourcis clavier", "Keyboard shortcuts")).open(&mut open).collapsible(false).resizable(false).show(ctx, |ui| {
                let rows = key_rows(&ctx, lang);
                egui::Grid::new("keys_grid").num_columns(2).spacing([16.0, 6.0]).show(ui, |ui| {
                    for (k, v) in rows {
                        ui.label(RichText::new(k).monospace().strong());
                        ui.label(v);
                        ui.end_row();
                    }
                });
                ui.add_space(6.0);
                ui.label(RichText::new(t("Les raccourcis suivent le système : ⌘ sur macOS, Ctrl sous Windows et Linux.", "Shortcuts follow the system: ⌘ on macOS, Ctrl on Windows and Linux.")).small().color(grey()));
            });
            self.keys_open = open;
        }
        if self.help_open {
            let mut open = true;
            let keys = key_rows(&ctx, lang);
            egui::Window::new(t("Documentation", "Documentation")).open(&mut open).default_size([780.0, 540.0]).show(ctx, |ui| {
                help::show(ui, lang, &mut self.help, &keys);
            });
            self.help_open = open;
        }
        self.report_window(ctx);
        self.compare_window(ctx);
        self.write_window(ctx);
        self.raw_window(ctx);
        if self.about_open {
            let mut open = true;
            egui::Window::new(t("À propos de Regbee", "About Regbee")).open(&mut open).collapsible(false).resizable(false).show(ctx, |ui| {
                ui.horizontal(|ui| {
                    style::logo(ui, 36.0);
                    ui.heading("Regbee");
                });
                ui.label(format!("{} {}", t("Version", "Version"), env!("CARGO_PKG_VERSION")));
                ui.label(t("Explorateur de registres Modbus (TCP, RTU, RTU sur TCP).", "Modbus register explorer (TCP, RTU, RTU over TCP)."));
                ui.label("GPL-3.0-or-later");
            });
            self.about_open = open;
        }
    }

    fn list_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.heading(tr("Appareils", "Devices"));
        ui.horizontal(|ui| {
            if ui.button(tr("+ Ajouter", "+ Add")).clicked() {
                self.add_open = true;
            }
            if ui.button(tr("Scanner", "Scan")).clicked() {
                self.scan_open = true;
            }
        });
        if ui.add_enabled(!self.project.devices.is_empty(), egui::Button::new(tr("Vérifier tous", "Check all"))).on_hover_text(tr("Teste si chaque appareil répond", "Tests whether each device answers")).clicked() {
            self.ping_all(ctx);
        }
        ui.separator();
        if self.project.devices.is_empty() {
            ui.label(RichText::new(tr("Aucun appareil.\nAjoute-en un à la main ou lance un scan.", "No device.\nAdd one by hand or run a scan.")).color(grey()));
        }
        let mut pick = None;
        let mut del_dev = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            let pal = style::pal();
            for d in &self.project.devices {
                let st = self.status_of(d.id);
                let sel = self.selected == Some(d.id);
                let card_id = ui.scope_id().with(("card", d.id));
                let fill = if sel { pal.sel } else { pal.surface };
                let stroke = if sel { egui::Stroke::new(1.5, pal.accent) } else { egui::Stroke::new(1.0, pal.line) };
                let mut x_resp = None;
                let inner = egui::Frame::new().fill(fill).stroke(stroke).corner_radius(8).inner_margin(egui::Margin::symmetric(10, 8)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("●").color(st.color()).size(13.0));
                        ui.label(RichText::new(&d.name).family(style::semibold()));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            x_resp = Some(ui.add(egui::Button::new(RichText::new("×").color(grey())).small().frame(false)).on_hover_text(tr("Supprimer l'appareil", "Delete the device")));
                        });
                    });
                    ui.label(RichText::new(format!("{} · {} {}", st.label(), d.table.len(), tr("ligne(s)", "row(s)"))).small().color(st.color()));
                    ui.label(RichText::new(d.conn.label()).small().color(grey()));
                });
                let on_x = x_resp.as_ref().is_some_and(|r| r.hovered() || r.clicked());
                if x_resp.as_ref().is_some_and(|r| r.clicked()) {
                    del_dev = Some(d.id);
                }
                let over = ui.rect_contains_pointer(inner.response.rect) && !on_x;
                if over {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    if !sel {
                        ui.painter().rect_stroke(inner.response.rect, 8.0, egui::Stroke::new(1.0, pal.accent), egui::StrokeKind::Inside);
                    }
                    if ui.input(|i| i.pointer.primary_clicked()) {
                        pick = Some(d.id);
                    }
                }
                let _ = card_id;
                ui.add_space(6.0);
            }
        });
        if let Some(id) = del_dev {
            self.confirm = Some(Confirm::DeleteDevice(id));
        }
        if let Some(id) = pick {
            self.selected = Some(id);
        }
    }

    fn device_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let Some(id) = self.selected else {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| {
                ui.heading(tr("Aucun appareil sélectionné", "No device selected"));
                ui.label(tr("Ajoute un appareil (« Ajouter ») ou lance un scan (« Scanner »), puis clique dessus dans la liste.", "Add a device (“Add”) or run a scan (“Scan”), then click it in the list."));
            });
            return;
        };
        let Some(orig) = self.project.device(id).cloned() else {
            self.selected = None;
            return;
        };
        let mut dev = orig.clone();
        let st = self.status_of(id);
        let live_here = self.live.as_ref().map(|l| l.dev == id && !l.once).unwrap_or(false);

        if self.write_on.contains(&id) {
            let mut off = false;
            let lang = self.prefs.lang;
            egui::Frame::new().fill(Color32::from_rgb(170, 30, 30)).inner_margin(6.0).corner_radius(6.0).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("{} « {} » {}", lang.pick("⚠ ÉCRITURE ACTIVE sur", "⚠ WRITE MODE ON for"), dev.name, lang.pick("— ne jamais utiliser sur un équipement en production. Chaque écriture demande une confirmation.", "— never use on production equipment. Every write asks for confirmation."))).color(Color32::WHITE).strong());
                    if ui.button(lang.pick("Désactiver", "Disable")).clicked() {
                        off = true;
                    }
                });
            });
            ui.add_space(4.0);
            if off {
                self.write_on.remove(&id);
                self.status = format!("{} « {} »", tr("Écriture désactivée pour", "Writing disabled for"), dev.name);
            }
        }

        ui.horizontal(|ui| {
            ui.label(RichText::new("●").color(st.color()).size(22.0));
            ui.add(egui::TextEdit::singleline(&mut dev.name).font(egui::TextStyle::Heading).desired_width(320.0));
            egui::Frame::new().stroke(egui::Stroke::new(1.0, st.color())).corner_radius(99).inner_margin(egui::Margin::symmetric(10, 2)).show(ui, |ui| {
                ui.label(RichText::new(st.label()).family(style::semibold()).size(12.0).color(st.color()));
            });
            if let Some(e) = self.rt.get(&id).and_then(|r| r.error.clone()) {
                ui.label(RichText::new(format!("— {e}")).color(red()));
            }
        });
        if let Some(idn) = &dev.identity {
            ui.label(RichText::new(format!("{} : {idn}", tr("Identification", "Identification"))).color(grey()));
        }
        let mut reset_diag = false;
        {
            let pal = style::pal();
            let checks = dev.conn.check(&self.serial_ports);
            let (bad, warn) = (checks.iter().filter(|c| c.level == Level::Bad).count(), checks.iter().filter(|c| c.level == Level::Warn).count());
            let (summary, sum_col) = if bad > 0 {
                (format!("✘ {bad} {}", tr("à corriger", "to fix")), red())
            } else if warn > 0 {
                (format!("! {warn} {}", tr("à vérifier", "to check")), orange())
            } else {
                (tr("✔ cohérents", "✔ consistent").to_string(), green())
            };
            let open = self.panel_open;
            let mut toggle = false;
            let mut edit_after = self.edit_conn;
            egui::Frame::new().fill(pal.surface).stroke(egui::Stroke::new(1.0, pal.line)).corner_radius(12).show(ui, |ui| {
                ui.set_width(ui.available_width());
                let head = egui::Frame::new().inner_margin(egui::Margin::symmetric(16, 9)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(if open { "▾" } else { "▸" }).color(pal.accent));
                        ui.label(RichText::new(tr("Réglages et état de la liaison", "Link settings and status")).family(style::semibold()));
                        ui.label(RichText::new(summary).small().color(sum_col));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(RichText::new(if open { tr("Masquer", "Hide") } else { tr("Afficher", "Show") }).small().family(style::semibold()).color(pal.accent));
                        });
                    });
                });
                let r = ui.interact(head.response.rect, ui.scope_id().with("panel_head"), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                if r.clicked() {
                    toggle = true;
                }
                if open {
                    ui.painter().hline(head.response.rect.x_range(), head.response.rect.max.y, egui::Stroke::new(1.0, pal.line));
                    egui::Frame::new().inner_margin(egui::Margin::symmetric(16, 12)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let mut edit = self.edit_conn;
                        reset_diag = self.config_panel(ui, &mut dev.conn, id, &mut edit);
                        edit_after = edit;
                    });
                }
            });
            self.edit_conn = edit_after;
            if toggle {
                self.panel_open = !self.panel_open;
            }
        }
        ui.horizontal(|ui| {
            if live_here {
                if ui.button(tr("■ Arrêter la vue en direct", "■ Stop the live view")).clicked() {
                    self.stop_live();
                }
                ui.label(RichText::new(tr("● EN DIRECT", "● LIVE")).color(green()).strong());
            } else if ui.button(tr("▶ Vue en direct", "▶ Live view")).clicked() {
                self.start_live(ctx, id, false);
            }
            if ui.add_enabled(!live_here, egui::Button::new(tr("Lire une fois", "Read once"))).clicked() {
                self.start_live(ctx, id, true);
            }
            ui.label(tr("rafraîchir toutes les", "refresh every"));
            if ui.add(egui::DragValue::new(&mut self.interval_s).range(0.2..=60.0).speed(0.1).suffix(" s")).changed() {
                if let Some(l) = &self.live {
                    l.interval_ms.store((self.interval_s * 1000.0) as u64, Ordering::Relaxed);
                }
            }
            ui.separator();
            let cmp_label = format!("{} ({})", self.t("Comparer", "Compare"), self.pins.len());
            if ui.button(cmp_label).on_hover_text(self.t("Comparer des lignes avant / après, sur un ou plusieurs appareils", "Compare chosen rows, before / after, on one or several devices")).clicked() {
                self.cmp_open = true;
            }
            let w_on = self.write_on.contains(&id);
            let wlabel = if w_on { RichText::new(self.t("Écriture ACTIVE", "Write ACTIVE")).color(Color32::WHITE).strong() } else { RichText::new(self.t("Écriture", "Write")) };
            let mut wbtn = egui::Button::new(wlabel);
            if w_on {
                wbtn = wbtn.fill(Color32::from_rgb(190, 40, 40));
            }
            if ui.add(wbtn).on_hover_text(self.t("Lecture seule par défaut : active l'écriture appareil par appareil", "Read-only by default: enable writing device by device")).clicked() {
                if w_on {
                    self.write_on.remove(&id);
                    self.status = format!("{} « {} »", tr("Écriture désactivée pour", "Writing disabled for"), dev.name);
                } else {
                    self.write_dlg = Some(WriteDlg { dev: id, check: None, text: String::new(), gate: String::new(), verify: true, reversible: false, steps: None, busy: false });
                }
            }
            ui.menu_button(self.t("Groupes", "Groups"), |ui| {
                table::groups_editor(ui, &mut dev, self.prefs.lang);
            });
            ui.menu_button(tr("+ Ajouter des lignes", "+ Add rows"), |ui| {
                if ui.button(tr("Une ligne manuelle", "One manual row")).clicked() {
                    let n = dev.table.len() + 1;
                    dev.table.push(new_check(n));
                    ui.close();
                }
                if ui.button(tr("Importer un fichier CSV…", "Import a CSV file…")).clicked() {
                    ui.close();
                    self.import_csv_for(id);
                }
                if ui.button(tr("Lire l'appareil et proposer les adresses…", "Read the device and suggest addresses…")).clicked() {
                    self.explore = Some(id);
                    ui.close();
                }
                ui.menu_button(tr("Appliquer un modèle", "Apply a template"), |ui| {
                    if self.project.templates.is_empty() {
                        ui.label(RichText::new(tr("Aucun modèle enregistré", "No saved template")).color(grey()));
                    }
                    for t in self.project.templates.clone() {
                        if ui.button(format!("{} ({} {})", t.name, t.rows.len(), tr("lignes", "rows"))).clicked() {
                            for r in t.rows {
                                if !dev.table.iter().any(|c| c.zone == r.zone && c.address == r.address) {
                                    dev.table.push(r);
                                }
                            }
                            ui.close();
                        }
                    }
                });
                if ui.add_enabled(!dev.table.is_empty(), egui::Button::new(tr("Enregistrer cette table comme modèle…", "Save this table as a template…"))).clicked() {
                    self.template_name = Some(dev.name.clone());
                    ui.close();
                }
            });
        });

        // Bilan
        let res = self.rt.get(&id).map(|r| r.results.as_slice()).unwrap_or(&[]);
        let ok = res.iter().filter(|r| r.ok).count();
        let ko = res.iter().filter(|r| !r.ok).count();
        ui.horizontal(|ui| {
            ui.strong(format!("{} : {} {}", tr("Table d'échange", "Exchange table"), dev.table.len(), tr("ligne(s)", "row(s)")));
            if !res.is_empty() {
                ui.label(RichText::new(format!("✔ {ok}")).color(green()).strong());
                if ko > 0 {
                    ui.label(RichText::new(format!("✘ {ko}")).color(red()).strong());
                }
                if let Some(t) = self.rt.get(&id).and_then(|r| r.last) {
                    ui.label(RichText::new(format!("{} {}", tr("dernière lecture", "last read"), ago(t.elapsed().as_secs()))).color(grey()));
                }
            }
        });
        ui.separator();

        // Table
        let before = dev.table.clone();
        let lang = self.prefs.lang;
        let (cols, hidden) = table::resolve_cols(self.prefs.ui_mode, &self.prefs.custom_cols, self.prefs.hide_empty, &dev, res);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(lang.pick("Mode :", "Mode:")).color(grey()));
            let mut mode = self.prefs.ui_mode;
            for (m, fr, en) in [(UiMode::Simple, "Simplifié", "Simple"), (UiMode::Expert, "Expert", "Expert"), (UiMode::Custom, "Personnalisé", "Custom")] {
                ui.selectable_value(&mut mode, m, lang.pick(fr, en));
            }
            let mut changed = mode != self.prefs.ui_mode;
            self.prefs.ui_mode = mode;
            if mode == UiMode::Custom {
                ui.separator();
                let cc = &mut self.prefs.custom_cols;
                for (flag, fr, en) in [(&mut cc.zone, "Zone", "Zone"), (&mut cc.addr, "Adresse", "Address"), (&mut cc.fmt, "Format", "Format"), (&mut cc.scale, "Coef./décalage", "Scale/offset"), (&mut cc.unit, "Unité", "Unit"), (&mut cc.raw, "Brut", "Raw")] {
                    changed |= ui.checkbox(flag, lang.pick(fr, en)).changed();
                }
            }
            if changed {
                self.prefs.save();
            }
            if !hidden.is_empty() {
                ui.separator();
                let names: Vec<&str> = hidden.iter().map(|k| table::col_name(k, lang)).collect();
                ui.label(RichText::new(format!("{} {}", lang.pick("Colonnes vides masquées :", "Empty columns hidden:"), names.join(", "))).color(grey()).small());
                if ui.small_button(lang.pick("tout afficher", "show all")).clicked() {
                    self.prefs.hide_empty = false;
                    self.prefs.save();
                }
            }
        });
        let pinned: Vec<bool> = dev.table.iter().map(|c| self.pins.contains(&(id, c.zone.clone(), c.address))).collect();
        let mut changed: HashMap<usize, String> = HashMap::new();
        if let Some(snap) = &self.snap {
            for (i, c) in dev.table.iter().enumerate() {
                let (Some(before), Some(Some(now))) = (snap.vals.get(&(id, c.zone.clone(), c.address)), res.get(i).filter(|r| r.ok).map(|r| r.value.as_ref())) else { continue };
                if compare::changed(before, now) {
                    changed.insert(i, before.clone());
                }
            }
        }
        let opts = table::TableOpts { lang, addr_mode: self.prefs.addr_mode, width_gen: self.width_gen, results: res, cols, mode: self.prefs.ui_mode, pinned: &pinned, changed: &changed, write_on: self.write_on.contains(&id) };
        if dev.table.is_empty() {
            ui.add_space(20.0);
            ui.label(RichText::new(self.t("Table vide. Utilise « + Ajouter des lignes » : saisie manuelle, import CSV, lecture de l'appareil ou modèle.", "Empty table. Use “+ Add rows”: manual entry, CSV import, device read or template.")).color(grey()));
        }
        let tout = table::table_ui(ui, &mut dev, &opts);
        let remove = tout.remove;
        if let Some(i) = tout.open_raw {
            self.raw_dlg = Some((id, i));
        }
        if let Some(i) = tout.write_row {
            if let Some(c) = dev.table.get(i) {
                self.write_dlg = Some(WriteDlg { dev: id, check: Some(c.clone()), text: String::new(), gate: String::new(), verify: true, reversible: false, steps: None, busy: false });
            }
        }
        if let Some(i) = tout.toggle_pin {
            if let Some(c) = dev.table.get(i) {
                let key = (id, c.zone.clone(), c.address);
                match self.pins.iter().position(|k| *k == key) {
                    Some(p) => {
                        self.pins.remove(p);
                    }
                    None => self.pins.push(key),
                }
            }
        }
        if let Some((from, to)) = tout.moved {
            // la ligne déposée prend la place et le groupe de la ligne visée ; les résultats suivent
            if to < dev.table.len() && from < dev.table.len() && from != to {
                let g = dev.table[to].group.clone();
                move_row(&mut dev.table, from, to);
                dev.table[to].group = g;
                if let Some(rt) = self.rt.get_mut(&id) {
                    if rt.results.len() == dev.table.len() {
                        move_row(&mut rt.results, from, to);
                    }
                }
            }
        }
        if let Some(i) = remove {
            dev.table.remove(i);
        }

        if reset_diag {
            if let Some(rt) = self.rt.get_mut(&id) {
                rt.diag = Diag::default();
            }
        }

        // Écriture des modifications
        let table_changed = dev.table != before;
        if dev != orig {
            if table_changed {
                if let Some(rt) = self.rt.get_mut(&id) {
                    if rt.results.len() != dev.table.len() {
                        rt.results.clear();
                    }
                }
            }
            *self.project.device_mut(id).unwrap() = dev;
            if table_changed {
                self.sync_live();
            }
            self.mark_dirty();
        }
    }

    /// Résumé de la connexion de l'appareil sélectionné, pour la barre d'état.
    fn link_summary(&self) -> (String, Color32) {
        let Some(id) = self.selected else { return (tr("Aucun appareil sélectionné", "No device selected").to_string(), grey()) };
        let Some(d) = self.project.device(id) else { return (tr("Aucun appareil sélectionné", "No device selected").to_string(), grey()) };
        let st = self.status_of(id);
        match d.conn.link {
            Link::Serial => {
                if !self.serial_ports.iter().any(|p| *p == d.conn.serial) && st == Status::Offline {
                    (format!("{} {} {}", tr("Port", "Port"), d.conn.serial, tr("introuvable : adaptateur non branché ?", "not found: adapter unplugged?")), red())
                } else if st == Status::Offline {
                    (tr("Port série ouvert, mais l'appareil ne répond pas", "Serial port open, but the device does not answer").to_string(), orange())
                } else if st == Status::Online {
                    (format!("{} {} · {} 8{}1", tr("Port série ouvert :", "Serial port open:"), self.port_labels.get(&d.conn.serial).cloned().unwrap_or_else(|| d.conn.serial.clone()), d.conn.baud, d.conn.parity.label()), green())
                } else {
                    (format!("{} {} · {}", tr("Port série", "Serial port"), d.conn.serial, tr("pas encore vérifié", "not checked yet")), grey())
                }
            }
            _ => {
                let addr = format!("{}:{}", d.conn.host, d.conn.port);
                match st {
                    Status::Offline => (format!("{} {addr} {}", tr("Connexion à", "Connection to"), tr("refusée ou sans réponse", "refused or unanswered")), red()),
                    Status::Online => (format!("{} {addr}", tr("Connecté à", "Connected to")), green()),
                    _ => (format!("{} {addr}", tr("Pas encore connecté à", "Not connected yet to")), grey()),
                }
            }
        }
    }

    /// Panneau « Configuration & état » : réglages utilisés (avec vérification) et diagnostic de la liaison.
    /// Renvoie `true` si l'utilisateur demande la remise à zéro des compteurs.
    fn config_panel(&self, ui: &mut egui::Ui, conn: &mut Conn, id: u64, edit: &mut bool) -> bool {
        let mut reset = false;
        let checks = conn.check(&self.serial_ports);
        let (bad, warn) = (checks.iter().filter(|c| c.level == Level::Bad).count(), checks.iter().filter(|c| c.level == Level::Warn).count());
        let rt = self.rt.get(&id);
        let st = self.status_of(id);
        let gap = ui.spacing().item_spacing.x;
        ui.spacing_mut().item_spacing.x = 28.0;
        ui.columns(2, |cols| {
            cols[0].spacing_mut().item_spacing.x = gap;
            cols[1].spacing_mut().item_spacing.x = gap;
            // ---- Réglages utilisés
            let ui = &mut cols[0];
            ui.horizontal(|ui| {
                ui.label(RichText::new(tr("Réglages de communication utilisés", "Communication settings in use")).family(style::semibold()));
                if bad > 0 {
                    ui.label(RichText::new(format!("✘ {bad} {}", tr("à corriger", "to fix"))).color(red()).strong());
                } else if warn > 0 {
                    ui.label(RichText::new(format!("⚠ {warn} {}", tr("à vérifier", "to check"))).color(orange()).strong());
                } else {
                    ui.label(RichText::new(tr("✔ cohérents", "✔ consistent")).color(green()).strong());
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let pal = style::pal();
                    let label = RichText::new(if *edit { tr("Terminer", "Done") } else { tr("Modifier", "Edit") }).size(12.0).family(style::semibold());
                    let b = if *edit { egui::Button::new(label.color(pal.on_accent)).fill(pal.accent).stroke(egui::Stroke::new(1.0, pal.accent)) } else { egui::Button::new(label.color(pal.accent)).stroke(egui::Stroke::new(1.0, pal.accent)) };
                    if ui.add(b.small()).clicked() {
                        *edit = !*edit;
                    }
                });
            });
            if *edit {
                conn_form(ui, conn, &self.serial_ports, &self.port_labels, id);
            }
            if !*edit {
            egui::Grid::new(("cfg", id)).num_columns(3).spacing([8.0, 3.0]).show(ui, |ui| {
                for c in &checks {
                    let (icon, color) = match c.level {
                        Level::Ok => ("✔", green()),
                        Level::Info => ("i", style::pal().info),
                        Level::Warn => ("!", orange()),
                        Level::Bad => ("✘", red()),
                    };
                    let port_name = if conn.link == Link::Serial && c.label == tr("Port série", "Serial port") { self.port_labels.get(&c.value).cloned() } else { None };
                    let (value, note) = match &port_name {
                        Some(n) => (n.clone(), format!("{} · {}", c.value, c.note)),
                        None => (c.value.clone(), c.note.clone()),
                    };
                    ui.vertical(|ui| {
                        style::status_icon(ui, icon, color);
                    });
                    ui.vertical(|ui| {
                        ui.add(egui::Label::new(RichText::new(&c.label).color(grey())).wrap_mode(egui::TextWrapMode::Extend));
                    });
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.label(RichText::new(value).family(style::semibold()));
                        if !note.is_empty() {
                            ui.add(egui::Label::new(RichText::new(note).small().color(if matches!(c.level, Level::Ok | Level::Info) { grey() } else { color })).wrap());
                        }
                    });
                    ui.end_row();
                }
            });
            }

            // ---- Diagnostic de la liaison
            let ui = &mut cols[1];
            ui.horizontal(|ui| {
                ui.label(RichText::new(tr("État de la liaison", "Link status")).family(style::semibold()));
                if ui.small_button(tr("Remettre à zéro", "Reset")).on_hover_text(tr("Remet les compteurs à zéro", "Resets the counters")).clicked() {
                    reset = true;
                }
            });
            let d = rt.map(|r| &r.diag);
            let row = |ui: &mut egui::Ui, k: &str, v: RichText| {
                ui.label(RichText::new(k).color(grey()));
                ui.label(v.family(style::semibold()));
                ui.end_row();
            };
            egui::Grid::new(("diag", id)).num_columns(2).spacing([8.0, 3.0]).show(ui, |ui| {
                let unstable = d.is_some_and(|d| d.unstable());
                if unstable && st == Status::Online {
                    row(ui, tr("État", "Status"), RichText::new(tr("● instable (réponses perdues)", "● unstable (lost answers)")).color(orange()));
                } else {
                    row(ui, tr("État", "Status"), RichText::new(format!("● {}", st.label())).color(st.color()));
                }
                let Some(d) = d else {
                    row(ui, tr("Mesures", "Measurements"), RichText::new(tr("lance « Vue en direct », « Lire une fois » ou « Vérifier tous »", "start “Live view”, “Read once” or “Check all”")).color(grey()));
                    return;
                };
                match (d.connect_ms, d.ping_ms) {
                    (Some(ms), _) => row(ui, tr("Connexion", "Connection"), RichText::new(format!("{} {}", tr("établie en", "established in"), fmt_ms(ms))).color(green())),
                    (None, Some(ms)) => row(ui, tr("Dernier test", "Last test"), RichText::new(format!("{} {}", tr("réponse en", "answer in"), fmt_ms(ms))).color(green())),
                    _ => {}
                }
                if d.n_avg > 0 {
                    let avg = d.sum_avg_ms / d.n_avg as f64;
                    row(ui, tr("Temps de réponse", "Response time"), RichText::new(format!("{}/{} ({} {}, max {})", fmt_ms(d.last_avg_ms), tr("requête", "request"), tr("moy.", "avg"), fmt_ms(avg), fmt_ms(d.max_avg_ms))).strong());
                    row(ui, tr("Dernier tour", "Last cycle"), RichText::new(format!("{} {} {} {}", d.last_rows, tr("ligne(s) en", "row(s) in"), fmt_ms(d.last_cycle_ms), "")));
                }
                if !d.win.is_empty() {
                    let fails = d.fails();
                    let n = d.win.len();
                    let pct = 100.0 * (n - fails) as f64 / n as f64;
                    let col = if d.unstable() { red() } else if fails > 0 { grey() } else { green() };
                    ui.label(RichText::new(tr("Qualité récente", "Recent quality")).color(grey()));
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            let tail = if !d.unstable() && fails > 0 { format!(" · {}", tr("rétabli", "restored")) } else { String::new() };
                            ui.label(RichText::new(format!("{} {} {n} ({pct:.0} %){tail}", n - fails, tr("sur", "out of"))).family(style::semibold()).color(col));
                        });
                        // 20 cases : la plus récente à droite.
                        let (rect, resp) = ui.allocate_exact_size(egui::vec2(Diag::WIN as f32 * 9.0, 12.0), egui::Sense::hover());
                        let pad = Diag::WIN - n;
                        for i in 0..Diag::WIN {
                            let r = egui::Rect::from_min_size(rect.min + egui::vec2(i as f32 * 9.0, 0.0), egui::vec2(7.0, 12.0));
                            let c = if i < pad { style::pal().line } else if d.win[i - pad] { style::ok() } else { style::bad() };
                            ui.painter().rect_filled(r, 2.0, c);
                        }
                        resp.on_hover_text(tr("20 dernières requêtes (la plus récente à droite). Alerte si plus de 2 échecs ; elle se lève toute seule quand la fenêtre redevient propre.", "Last 20 requests (most recent on the right). Alert if more than 2 failures; it clears by itself when the window is clean again."));
                    });
                    ui.end_row();
                }
                if d.requests > 0 {
                    // Une exception Modbus prouve que l'appareil répond : ce n'est pas une panne de liaison.
                    let answered = d.ok + d.exceptions;
                    let rate = 100.0 * answered as f64 / d.requests as f64;
                    let color = if rate >= 99.0 { green() } else if rate >= 90.0 { orange() } else { red() };
                    row(ui, tr("Depuis le début", "Since the start"), RichText::new(format!("{answered} {} {} {} ({rate:.1} %)", tr("sur", "of"), d.requests, tr("requêtes", "requests"))).color(color).strong());
                    if d.timeouts + d.other > 0 {
                        row(ui, tr("Erreurs de liaison", "Link errors"), RichText::new(format!("{} {} · {} {}", d.timeouts, tr("délai(s) dépassé(s)", "timeout(s)"), d.other, tr("autre(s) (trame, CRC…)", "other (frame, CRC…)"))).color(red()));
                    }
                    if d.exceptions > 0 {
                        row(ui, tr("Adresses refusées", "Rejected addresses"), RichText::new(format!("{} {}", d.exceptions, tr("exception(s) Modbus (ligne invalide ?)", "Modbus exception(s) (invalid row?)"))).color(orange()));
                    }
                }
                if d.connects > 1 {
                    row(ui, "Reconnexions", RichText::new(format!("{}", d.connects - 1)).color(orange()));
                }
                if d.conn_errors > 0 {
                    row(ui, tr("Échecs de connexion", "Connection failures"), RichText::new(format!("{}", d.conn_errors)).color(red()));
                }
                if let Some((e, t)) = &d.last_error {
                    row(ui, tr("Dernière erreur", "Last error"), RichText::new(format!("{e} ({})", ago(t.elapsed().as_secs()))).color(red()));
                }
                if let Some(t) = rt.and_then(|r| r.last) {
                    row(ui, tr("Dernière lecture", "Last read"), RichText::new(ago(t.elapsed().as_secs())).color(grey()));
                }
            });
            // Barre verticale entre les deux colonnes.
            let x = cols[1].max_rect().min.x - 14.0;
            let top = cols[0].max_rect().min.y;
            let bottom = cols[0].min_rect().max.y.max(cols[1].min_rect().max.y);
            cols[0].painter().vline(x, top..=bottom, egui::Stroke::new(1.0, style::pal().line));
        });
        ui.spacing_mut().item_spacing.x = gap;
        ui.add_space(2.0);
        reset
    }

    /// Assistant « Ajouter un appareil » : 1 · Liaison, 2 · Réglages, 3 · Test.
    fn wizard(&mut self, ctx: &egui::Context) {
        let pal = style::pal();
        let mut open = true;
        let mut step = self.wiz_step;
        let mut conn = self.add_conn.clone();
        let mut name = self.add_name.clone();
        let mut cancel = false;
        let mut run_test = false;
        let mut add_now = false;
        let mut refresh = false;
        let ports = self.serial_ports.clone();
        let labels = self.port_labels.clone();
        let tests = self.wiz_tests.clone();
        let busy = self.wiz_busy;
        let titles = [tr("1 · Liaison", "1 · Link"), tr("2 · Réglages", "2 · Settings"), tr("3 · Test", "3 · Test")];
        egui::Window::new(tr("Ajouter un appareil", "Add a device")).open(&mut open).collapsible(false).resizable(false).default_width(560.0).show(ctx, |ui| {
            ui.set_width(540.0);
            // ---- barre des étapes
            ui.columns(3, |cols| {
                for (i, c) in cols.iter_mut().enumerate() {
                    let (rect, _) = c.allocate_exact_size(egui::vec2(c.available_width(), 4.0), egui::Sense::hover());
                    c.painter().rect_filled(rect, 2.0, if i + 1 <= step as usize { pal.accent } else { pal.line });
                    let col = if i + 1 == step as usize { pal.ink } else { pal.mute };
                    c.label(RichText::new(titles[i]).small().family(style::semibold()).color(col));
                }
            });
            ui.add_space(10.0);
            match step {
                1 => {
                    ui.label(RichText::new(tr("Comment l'appareil est-il relié à cet ordinateur ?", "How is the device connected to this computer?")).family(style::semibold()).size(14.0));
                    ui.add_space(4.0);
                    let defs = [
                        (Link::Tcp, "Ethernet (Modbus TCP)", tr("L'appareil a une adresse IP sur le réseau. Cas le plus courant.", "The device has an IP address on the network. Most common case.")),
                        (Link::RtuTcp, tr("Passerelle série vers Ethernet (RTU sur TCP)", "Serial-to-Ethernet gateway (RTU over TCP)"), tr("Un boîtier (Moxa NPort, ioLogik…) relie un bus RS-485 au réseau.", "A box (Moxa NPort, ioLogik…) links an RS-485 bus to the network.")),
                        (Link::Serial, tr("Série RS-485 ou USB (Modbus RTU)", "Serial RS-485 or USB (Modbus RTU)"), tr("Adaptateur USB vers RS-485 branché sur cet ordinateur.", "USB-to-RS-485 adapter plugged into this computer.")),
                    ];
                    for (i, (l, title, text)) in defs.iter().enumerate() {
                        let sel = conn.link == *l;
                        let r = egui::Frame::new()
                            .fill(if sel { pal.sel } else { pal.surface })
                            .stroke(egui::Stroke::new(if sel { 2.0 } else { 1.0 }, if sel { pal.accent } else { pal.line }))
                            .corner_radius(12)
                            .inner_margin(egui::Margin::symmetric(14, 10))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(RichText::new(*title).family(style::semibold()).size(14.0));
                                ui.label(RichText::new(*text).small().color(pal.mute));
                            })
                            .response;
                        let resp = ui.interact(r.rect, ui.scope_id().with(("wiz_link", i)), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                        if resp.clicked() {
                            conn.link = *l;
                            if *l == Link::Serial && conn.serial.is_empty() {
                                conn.serial = ports.first().cloned().unwrap_or_default();
                            }
                        }
                        ui.add_space(2.0);
                    }
                }
                2 => {
                    let t = match conn.link {
                        Link::Tcp => tr("Réglages de la liaison Ethernet", "Ethernet link settings"),
                        Link::RtuTcp => tr("Réglages de la passerelle", "Gateway settings"),
                        Link::Serial => tr("Réglages de la liaison série", "Serial link settings"),
                    };
                    ui.label(RichText::new(t).family(style::semibold()).size(14.0));
                    ui.add_space(4.0);
                    egui::Frame::new().fill(pal.surface).stroke(egui::Stroke::new(1.0, pal.line)).corner_radius(12).inner_margin(egui::Margin::same(14)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        conn_form(ui, &mut conn, &ports, &labels, 0);
                        if conn.link == Link::Serial {
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                if ui.button(tr("↻ Actualiser les ports", "↻ Refresh ports")).clicked() {
                                    refresh = true;
                                }
                                ui.label(RichText::new(tr("Le nom vient du fabricant de l'adaptateur (USB).", "The name comes from the adapter's manufacturer (USB).")).small().color(pal.mute));
                            });
                        }
                    });
                    ui.add_space(6.0);
                    egui::Frame::new().fill(pal.sel).corner_radius(10).inner_margin(egui::Margin::symmetric(12, 8)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(tr("Si les valeurs lues sont décalées d'un cran, change « Adresses » plus tard dans « Réglages et état de la liaison ».", "If the values read are off by one, change “Addresses” later in “Link settings and status”.")).small());
                    });
                }
                _ => {
                    ui.label(RichText::new(tr("Test de connexion", "Connection test")).family(style::semibold()).size(14.0));
                    ui.add_space(4.0);
                    egui::Frame::new().fill(pal.surface).stroke(egui::Stroke::new(1.0, pal.line)).corner_radius(12).inner_margin(egui::Margin::same(14)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        match &tests {
                            None => {
                                ui.horizontal(|ui| {
                                    ui.spinner();
                                    ui.label(RichText::new(tr("Test en cours…", "Testing…")).color(pal.mute));
                                });
                            }
                            Some(v) => {
                                egui::Grid::new("wiz_tests").num_columns(3).spacing([10.0, 8.0]).show(ui, |ui| {
                                    for tst in v {
                                        match tst.ok {
                                            Some(true) => { style::status_icon(ui, "✔", green()); }
                                            Some(false) => { style::status_icon(ui, "✘", red()); }
                                            None => { ui.label(RichText::new("·").color(grey())); }
                                        }
                                        ui.label(RichText::new(&tst.label).family(style::semibold()));
                                        let col = if tst.ok == Some(false) { red() } else { grey() };
                                        ui.label(RichText::new(&tst.detail).small().color(col));
                                        ui.end_row();
                                    }
                                });
                            }
                        }
                    });
                    if let Some(v) = &tests {
                        ui.add_space(6.0);
                        let all_ok = v.iter().all(|t| t.ok == Some(true));
                        let (txt, col) = if all_ok { (tr("L'appareil est joignable avec ces réglages.", "The device is reachable with these settings."), green()) } else { (tr("Le test a échoué : reviens corriger les réglages, ou ajoute quand même l'appareil (hors ligne).", "The test failed: go back to fix the settings, or add the device anyway (offline)."), red()) };
                        ui.label(RichText::new(txt).family(style::semibold()).color(col));
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(tr("Nom dans la liste :", "Name in the list:")).color(pal.mute));
                        ui.add(egui::TextEdit::singleline(&mut name).hint_text(tr("ex : Compteur atelier", "e.g. Workshop meter")).desired_width(280.0));
                    });
                    ui.add_space(6.0);
                    egui::Frame::new().fill(pal.sel).corner_radius(10).inner_margin(egui::Margin::symmetric(12, 8)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(tr("L'appareil sera ajouté avec une table vide. Tu pourras ensuite la remplir (saisie, CSV, lecture de l'appareil ou modèle).", "The device will be added with an empty table. You can then fill it (typing, CSV, reading the device or a template).")).small());
                    });
                }
            }
            ui.add_space(10.0);
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button(tr("Annuler", "Cancel")).clicked() {
                    cancel = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let primary = |t: &str| egui::Button::new(RichText::new(t).color(pal.on_accent).family(style::semibold())).fill(pal.accent);
                    match step {
                        1 => {
                            if ui.add(primary(tr("Suivant", "Next"))).clicked() {
                                step = 2;
                            }
                        }
                        2 => {
                            if ui.add(primary(tr("Tester la connexion", "Test the connection"))).clicked() {
                                step = 3;
                                run_test = true;
                            }
                        }
                        _ => {
                            let ok = tests.as_ref().is_some_and(|v| v.iter().all(|t| t.ok == Some(true)));
                            let label = if ok || busy || tests.is_none() { tr("Ajouter à la liste", "Add to the list") } else { tr("Ajouter quand même", "Add anyway") };
                            if ui.add_enabled(!busy && tests.is_some(), primary(label)).clicked() {
                                add_now = true;
                            }
                            if ui.add_enabled(!busy, egui::Button::new(tr("Relancer le test", "Retest"))).clicked() {
                                run_test = true;
                            }
                        }
                    }
                    if step > 1 && ui.button(tr("Retour", "Back")).clicked() {
                        step -= 1;
                        run_test = false;
                    }
                });
            });
        });
        if cancel {
            open = false;
        }
        if refresh {
            self.serial_ports = list_serial_ports();
            self.port_labels = serial_port_labels();
            if conn.serial.is_empty() || !self.serial_ports.contains(&conn.serial) {
                if let Some(p) = self.serial_ports.first() {
                    conn.serial = p.clone();
                }
            }
        }
        if run_test {
            self.wiz_busy = true;
            self.wiz_tests = None;
            let (tx, ctx2, c2, ports2) = (self.tx.clone(), ctx.clone(), conn.clone(), self.serial_ports.clone());
            let pn = self.port_labels.get(&conn.serial).cloned().unwrap_or_else(|| conn.serial.clone());
            std::thread::spawn(move || {
                let _ = tx.send(Msg::WizTested(wiz_test(&c2, &ports2, &pn)));
                ctx2.request_repaint();
            });
        }
        self.add_conn = conn;
        self.add_name = name;
        self.wiz_step = step;
        if add_now {
            let all_ok = self.wiz_tests.as_ref().is_some_and(|v| v.iter().all(|t| t.ok == Some(true)));
            let nm = if self.add_name.trim().is_empty() { format!("{} {}", tr("Appareil", "Device"), self.project.devices.len() + 1) } else { self.add_name.trim().to_string() };
            let id = self.project.add_device(nm, self.add_conn.clone(), None, false);
            self.selected = Some(id);
            let rt = self.rt.entry(id).or_default();
            rt.status = Some(if all_ok { Status::Online } else { Status::Offline });
            self.mark_dirty();
            self.status = tr("Appareil ajouté. Clique sur « Vue en direct » ou ajoute des lignes à sa table.", "Device added. Click “Live view” or add rows to its table.").into();
            open = false;
        }
        if !open {
            self.add_open = false;
            self.wiz_step = 1;
            self.wiz_tests = None;
            self.wiz_busy = false;
            self.add_name.clear();
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        // ---- Assistant d'ajout d'un appareil (3 étapes : liaison, réglages, test)
        if self.add_open {
            self.wizard(ctx);
        }

        // ---- Scan
        if self.scan_open {
            let mut open = true;
            egui::Window::new(tr("Scanner", "Scan")).open(&mut open).default_width(520.0).show(ctx, |ui| {
                ui.label(tr("Les appareils trouvés sont ajoutés à la liste avec l'état « détecté ».", "Devices found are added to the list with the status “found”."));
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.scan_serial, false, "Ethernet (IP)");
                    ui.selectable_value(&mut self.scan_serial, true, tr("Série RS-485 / USB", "Serial RS-485 / USB"));
                });
                ui.separator();
                if !self.scan_serial {
                    ui.horizontal(|ui| {
                        ui.label(tr("Plage d'adresses IP :", "IP address range:"));
                        ui.add(egui::TextEdit::singleline(&mut self.range).desired_width(200.0).hint_text("192.168.1.0/24"));
                    });
                    ui.horizontal(|ui| {
                        ui.label(tr("Type :", "Type:"));
                        ui.selectable_value(&mut self.net_framing, Framing::Tcp, "Modbus TCP");
                        ui.selectable_value(&mut self.net_framing, Framing::RtuOverTcp, tr("RTU sur TCP (passerelle)", "RTU over TCP (gateway)"));
                    });
                    ui.horizontal(|ui| {
                        ui.label(tr("Adresses esclaves à essayer :", "Slave addresses to try:"));
                        ui.add(egui::TextEdit::singleline(&mut self.net_units).desired_width(100.0));
                        ui.label(RichText::new(tr("ex : 1  ou  1-10", "e.g. 1  or  1-10")).color(grey()));
                        ui.label(tr("Port :", "Port:"));
                        ui.add(egui::DragValue::new(&mut self.net_port).range(1..=65535));
                    });
                } else {
                    ui.horizontal(|ui| {
                        ui.label(tr("Ports série :", "Serial ports:"));
                        if ui.button(tr("↻ Actualiser", "↻ Refresh")).clicked() {
                            self.serial_ports = list_serial_ports();
                            self.port_labels = serial_port_labels();
                            self.serial_sel = vec![true; self.serial_ports.len()];
                        }
                    });
                    if self.serial_ports.is_empty() {
                        ui.label(RichText::new(tr("Aucun port série détecté. Branche l'adaptateur (driver installé), puis actualise.", "No serial port detected. Plug in the adapter (driver installed), then refresh.")).color(red()));
                    }
                    for (i, p) in self.serial_ports.iter().enumerate() {
                        ui.checkbox(&mut self.serial_sel[i], p);
                    }
                    ui.horizontal(|ui| {
                        ui.label(tr("Vitesses :", "Speeds:"));
                        for (i, b) in [9600, 19200, 38400, 115200].iter().enumerate() {
                            ui.checkbox(&mut self.bauds[i], b.to_string());
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label(tr("Parité :", "Parity:"));
                        for (i, n) in [tr("aucune", "none"), tr("paire", "even"), tr("impaire", "odd")].iter().enumerate() {
                            ui.checkbox(&mut self.parities[i], *n);
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label(tr("Adresses esclaves :", "Slave addresses:"));
                        ui.add(egui::TextEdit::singleline(&mut self.serial_units).desired_width(100.0));
                    });
                    ui.label(RichText::new(tr("⚠ Plus il y a de combinaisons, plus c'est long : ne coche que ce que tu connais.", "⚠ The more combinations, the longer it takes: tick only what you know.")).color(grey()));
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.add_enabled(!self.scan_busy, egui::Button::new(tr("Lancer le scan", "Start the scan"))).clicked() {
                        self.start_scan(ctx);
                    }
                    if self.scan_busy {
                        ui.spinner();
                    }
                    if self.scan_found > 0 || self.scan_busy {
                        ui.label(format!("{} {}, {} {}", self.scan_found, tr("trouvé(s)", "found"), self.scan_new, tr("nouveau(x)", "new")));
                    }
                });
            });
            self.scan_open = open;
        }

        // ---- Exploration
        if let Some(id) = self.explore {
            let mut open = true;
            egui::Window::new(tr("Lire l'appareil et proposer les adresses", "Read the device and suggest addresses")).open(&mut open).collapsible(false).show(ctx, |ui| {
                ui.label(tr("Le logiciel interroge l'appareil (lecture seule) et ajoute à sa table chaque adresse qui répond.", "The software queries the device (read-only) and adds every answering address to its table."));
                ui.horizontal(|ui| {
                    ui.label(tr("Explorer les adresses 0 à :", "Explore addresses 0 to:"));
                    ui.add(egui::DragValue::new(&mut self.explore_max).range(1..=65536));
                });
                ui.label(RichText::new(tr("Les lignes ajoutées n'ont pas de valeur attendue : tu la renseignes ensuite.", "Added rows have no expected value: fill it in afterwards.")).color(grey()));
                ui.horizontal(|ui| {
                    if ui.add_enabled(!self.explore_busy, egui::Button::new(tr("Lancer l'exploration", "Start the exploration"))).clicked() {
                        self.start_explore(ctx, id);
                    }
                    if self.explore_busy {
                        ui.spinner();
                        ui.label(tr("exploration en cours…", "exploration running…"));
                    }
                });
            });
            if !open {
                self.explore = None;
            }
        }

        // ---- Enregistrer comme modèle
        if let Some(mut name) = self.template_name.take() {
            let mut keep = true;
            egui::Window::new(tr("Enregistrer comme modèle", "Save as template")).collapsible(false).resizable(false).show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(tr("Nom du modèle :", "Template name:"));
                    ui.text_edit_singleline(&mut name);
                });
                ui.horizontal(|ui| {
                    if ui.add_enabled(!name.trim().is_empty(), egui::Button::new(tr("Enregistrer", "Save"))).clicked() {
                        if let Some(d) = self.selected.and_then(|id| self.project.device(id)) {
                            let rows = d.table.clone();
                            self.project.templates.retain(|t| t.name != name.trim());
                            self.project.templates.push(Template { name: name.trim().to_string(), rows });
                            self.status = format!("{} « {} » {}.", tr("Modèle", "Template"), name.trim(), tr("enregistré", "saved"));
                            self.dirty = true;
                        }
                        keep = false;
                    }
                    if ui.button(tr("Annuler", "Cancel")).clicked() {
                        keep = false;
                    }
                });
            });
            if keep {
                self.template_name = Some(name);
            }
        }

        // ---- Gestion des modèles
        if self.templates_open {
            let mut open = true;
            let mut del = None;
            egui::Window::new(tr("Modèles de table", "Table templates")).open(&mut open).show(ctx, |ui| {
                if self.project.templates.is_empty() {
                    ui.label(RichText::new(tr("Aucun modèle. Depuis un appareil : + Ajouter des lignes > Enregistrer cette table comme modèle.", "No template. From a device: + Add rows > Save this table as a template.")).color(grey()));
                }
                for (i, t) in self.project.templates.iter().enumerate() {
                    ui.horizontal(|ui| {
                        ui.label(format!("{} — {} {}", t.name, t.rows.len(), tr("ligne(s)", "row(s)")));
                        if ui.small_button("×").clicked() {
                            del = Some(i);
                        }
                    });
                }
            });
            if let Some(i) = del {
                self.project.templates.remove(i);
                self.dirty = true;
            }
            self.templates_open = open;
        }

        // ---- Décodeur de trame
        if self.hex_open {
            let mut open = true;
            egui::Window::new(tr("Décodeur de trame hexa", "Hex frame decoder")).open(&mut open).default_width(760.0).show(ctx, |ui| self.hex_ui(ui));
            self.hex_open = open;
        }

        // ---- Confirmations
        if let Some(c) = &self.confirm {
            let (text, act): (String, u8) = match c {
                Confirm::DeleteDevice(id) => (format!("{} « {} » {}", tr("Supprimer", "Delete"), self.project.device(*id).map(|d| d.name.clone()).unwrap_or_default(), tr("et sa table d'échange ?", "and its exchange table?")), 0),
                Confirm::NewProject => (tr("Vider la liste d'appareils ? (la sauvegarde automatique précédente est conservée dans projet.bak.json)", "Clear the device list? (the previous autosave is kept in projet.bak.json)").into(), 1),
            };
            let mut close = false;
            let mut yes = false;
            egui::Window::new(tr("Confirmation", "Confirmation")).collapsible(false).resizable(false).show(ctx, |ui| {
                ui.label(text);
                ui.horizontal(|ui| {
                    if ui.button(tr("Oui", "Yes")).clicked() {
                        yes = true;
                        close = true;
                    }
                    if ui.button(tr("Annuler", "Cancel")).clicked() {
                        close = true;
                    }
                });
            });
            if yes {
                match (act, self.confirm.take()) {
                    (0, Some(Confirm::DeleteDevice(id))) => {
                        if self.live.as_ref().map(|l| l.dev == id).unwrap_or(false) {
                            self.stop_live();
                        }
                        self.project.devices.retain(|d| d.id != id);
                        self.write_on.remove(&id);
                        self.rt.remove(&id);
                        if self.selected == Some(id) {
                            self.selected = self.project.devices.first().map(|d| d.id);
                        }
                        self.mark_dirty();
                    }
                    _ => {
                        if let Some(p) = Project::autosave_path() {
                            let _ = std::fs::copy(&p, p.with_file_name("projet.bak.json"));
                        }
                        self.stop_live();
                        self.write_on.clear();
                        self.write_dlg = None;
                        self.project = Project::default();
                        self.rt.clear();
                        self.selected = None;
                        self.mark_dirty();
                    }
                }
            } else if close {
                self.confirm = None;
            }
        }
    }

    fn hex_ui(&mut self, ui: &mut egui::Ui) {
        ui.label(tr("Colle une trame (Modbus TCP, RTU avec CRC, ou simples octets de données), choisis le format, et compare avec la valeur attendue.", "Paste a frame (Modbus TCP, RTU with CRC, or plain data bytes), choose the format, and compare with the expected value."));
        ui.add(egui::TextEdit::multiline(&mut self.hex).desired_rows(3).desired_width(f32::INFINITY).font(egui::TextStyle::Monospace).hint_text("01 03 04 42 F6 E9 79 ..."));
        match parse_hex(&self.hex).and_then(|b| parse_frame(&b)) {
            Err(e) => {
                ui.label(RichText::new(format!("✘ {e}")).color(red()));
            }
            Ok(f) => {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(format!("{} : {}", tr("Trame", "Frame"), f.kind)).strong());
                    if let Some(u) = f.unit {
                        ui.label(format!("{} {u}", tr("esclave", "slave")));
                    }
                    if let Some(c) = f.function {
                        ui.label(format!("{} 0x{c:02X}", tr("fonction", "function")));
                    }
                    if let Some(ok) = f.crc_ok {
                        ui.label(RichText::new(if ok { "CRC valide" } else { "CRC INVALIDE" }).color(if ok { green() } else { red() }));
                    }
                });
                match f.payload {
                    Payload::Registers(regs) => decode_panel(ui, "hex", &regs, &mut self.hex_dec),
                    Payload::Exception(c) => {
                        ui.label(RichText::new(format!("{} 0x{c:02X} : {}", tr("Réponse d'exception", "Exception response"), regbee::protocol::exception_name(c))).color(red()));
                    }
                    Payload::Bits(b) => {
                        ui.monospace(b.iter().map(|&x| if x { '1' } else { '0' }).collect::<String>());
                    }
                    Payload::Request { fc, address, quantity } => {
                        ui.label(format!("{} FC{fc:02} : {} {address}, {} {quantity}", tr("Requête", "Request"), tr("adresse", "address"), tr("quantité", "quantity")));
                    }
                    Payload::Other(d) => {
                        ui.label(format!("{} ({} {})", tr("Fonction non décodable", "Function cannot be decoded"), d.len(), tr("octets", "bytes")));
                    }
                }
            }
        }
    }
}

/// Texte d'un raccourci selon le système (⌘N sur macOS, Ctrl+N ailleurs).
fn key_rows(ctx: &egui::Context, lang: Lang) -> Vec<(String, String)> {
    let t = |fr: &'static str, en: &'static str| lang.pick(fr, en).to_string();
    let quit = if cfg!(windows) { "Alt+F4".to_string() } else { shortcut_text(ctx, &SC_QUIT) };
    vec![
        (shortcut_text(ctx, &SC_NEW), t("Nouvel appareil", "New device")),
        (shortcut_text(ctx, &SC_OPEN), t("Ouvrir un projet", "Open a project")),
        (shortcut_text(ctx, &SC_SAVE), t("Enregistrer le projet sous…", "Save project as…")),
        (shortcut_text(ctx, &SC_EXPORT), t("Exporter un rapport", "Export a report")),
        (shortcut_text(ctx, &SC_JOURNAL), t("Journal des échanges", "Exchange log")),
        (shortcut_text(ctx, &SC_READ), t("Lire une fois", "Read once")),
        (shortcut_text(ctx, &SC_LIVE), t("Vue en direct : démarrer / arrêter", "Live view: start / stop")),
        (shortcut_text(ctx, &SC_SIDE), t("Afficher / masquer la liste des appareils", "Show / hide the device list")),
        (shortcut_text(ctx, &SC_KEYS), t("Raccourcis clavier", "Keyboard shortcuts")),
        (shortcut_text(ctx, &SC_HELP), t("Documentation", "Documentation")),
        (quit, t("Quitter", "Quit")),
    ]
}

fn shortcut_text(ctx: &egui::Context, sc: &KeyboardShortcut) -> String {
    ctx.format_shortcut(sc).replace("Slash", "/")
}

/// Édition d'une connexion (liaison, adresse/port, esclave).
fn ago(secs: u64) -> String {
    if tr("f", "e") == "e" { format!("{secs} s ago") } else { format!("il y a {secs} s") }
}

/// Formulaire de réglage de la liaison : une ligne par réglage (icône d'état, libellé, champ et note).
fn conn_form(ui: &mut egui::Ui, conn: &mut Conn, ports: &[String], labels: &std::collections::HashMap<String, String>, id: u64) {
    let pal = style::pal();
    let serial = conn.link == Link::Serial;
    let checks = conn.check(ports);
    // Position de chaque réglage dans la liste des vérifications.
    let (i_link, i_a, i_b, i_c, i_unit, i_base, i_to) = if serial { (0, 1, 2, 3, 4, 5, 6) } else { (0, 1, 2, usize::MAX, 3, 4, 5) };
    let status = |i: usize| -> (&'static str, Color32, String, Color32) {
        match checks.get(i) {
            Some(c) => {
                let (icon, col) = match c.level {
                    Level::Ok => ("✔", green()),
                    Level::Info => ("i", pal.info),
                    Level::Warn => ("!", orange()),
                    Level::Bad => ("✘", red()),
                };
                (icon, col, c.note.clone(), if matches!(c.level, Level::Ok | Level::Info) { grey() } else { col })
            }
            None => ("", grey(), String::new(), grey()),
        }
    };
    let row = |ui: &mut egui::Ui, i: usize, label: &str, body: &mut dyn FnMut(&mut egui::Ui), note: Option<String>| {
        let (icon, col, auto_note, ncol) = status(i);
        style::status_icon(ui, icon, col);
        ui.add(egui::Label::new(RichText::new(label).color(grey())).wrap_mode(egui::TextWrapMode::Extend));
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            body(ui);
            let n = note.unwrap_or(auto_note);
            if !n.is_empty() {
                ui.add(egui::Label::new(RichText::new(n).small().color(ncol)).wrap());
            }
        });
        ui.end_row();
    };
    egui::Grid::new(("cfg_form", id)).num_columns(3).spacing([10.0, 8.0]).show(ui, |ui| {
        row(ui, i_link, tr("Liaison", "Link"), &mut |ui| {
            let label = match conn.link {
                Link::Tcp => "Modbus TCP",
                Link::RtuTcp => tr("RTU sur TCP (passerelle)", "RTU over TCP (gateway)"),
                Link::Serial => tr("Série RTU (RS-485)", "Serial RTU (RS-485)"),
            };
            egui::ComboBox::from_id_salt(("f_link", id)).width(270.0).selected_text(label).show_ui(ui, |ui| {
                ui.selectable_value(&mut conn.link, Link::Tcp, "Modbus TCP");
                ui.selectable_value(&mut conn.link, Link::RtuTcp, tr("RTU sur TCP (passerelle)", "RTU over TCP (gateway)"));
                ui.selectable_value(&mut conn.link, Link::Serial, tr("Série RTU (RS-485)", "Serial RTU (RS-485)"));
            });
        }, None);
        if serial {
            let pname = |p: &str| labels.get(p).cloned().unwrap_or_else(|| p.to_string());
            let detected = ports.iter().any(|p| *p == conn.serial);
            let port_note = if detected && !conn.serial.is_empty() { Some(format!("{} · {}", conn.serial, tr("détecté sur cet ordinateur", "detected on this computer"))) } else { None };
            row(ui, i_a, tr("Port série", "Serial port"), &mut |ui| {
                let shown = if conn.serial.is_empty() { "—".to_string() } else { pname(&conn.serial) };
                egui::ComboBox::from_id_salt(("f_port", id)).width(270.0).selected_text(shown).show_ui(ui, |ui| {
                    for p in ports {
                        ui.selectable_value(&mut conn.serial, p.clone(), pname(p));
                    }
                });
                if !detected {
                    ui.add(egui::TextEdit::singleline(&mut conn.serial).desired_width(270.0).hint_text("COM3, /dev/ttyUSB0…"));
                }
            }, port_note);
            row(ui, i_b, tr("Vitesse", "Speed"), &mut |ui| {
                egui::ComboBox::from_id_salt(("f_baud", id)).width(270.0).selected_text(format!("{} baud", conn.baud)).show_ui(ui, |ui| {
                    for b in [1200u32, 2400, 4800, 9600, 19200, 38400, 57600, 115200] {
                        ui.selectable_value(&mut conn.baud, b, format!("{b} baud"));
                    }
                });
            }, None);
            row(ui, i_c, tr("Format des octets", "Byte format"), &mut |ui| {
                let t = match conn.parity {
                    ParityArg::None => tr("Aucune (8N1)", "None (8N1)"),
                    ParityArg::Even => tr("Paire (8E1)", "Even (8E1)"),
                    ParityArg::Odd => tr("Impaire (8O1)", "Odd (8O1)"),
                };
                egui::ComboBox::from_id_salt(("f_par", id)).width(270.0).selected_text(t).show_ui(ui, |ui| {
                    ui.selectable_value(&mut conn.parity, ParityArg::None, tr("Aucune (8N1)", "None (8N1)"));
                    ui.selectable_value(&mut conn.parity, ParityArg::Even, tr("Paire (8E1)", "Even (8E1)"));
                    ui.selectable_value(&mut conn.parity, ParityArg::Odd, tr("Impaire (8O1)", "Odd (8O1)"));
                });
            }, None);
        } else {
            row(ui, i_a, tr("Adresse IP ou nom", "IP address or name"), &mut |ui| {
                ui.add(egui::TextEdit::singleline(&mut conn.host).desired_width(270.0));
            }, None);
            row(ui, i_b, "Port", &mut |ui| {
                ui.add(egui::DragValue::new(&mut conn.port).range(1..=65535));
            }, None);
        }
        row(ui, i_unit, tr("Adresse esclave", "Slave address"), &mut |ui| {
            ui.add(egui::DragValue::new(&mut conn.unit).range(0..=255));
        }, None);
        row(ui, i_to, tr("Délai de réponse (ms)", "Response timeout (ms)"), &mut |ui| {
            ui.add(egui::DragValue::new(&mut conn.timeout_ms).range(100..=10000).speed(10.0));
        }, None);
        row(ui, i_base, tr("Adresses", "Addresses"), &mut |ui| {
            egui::Frame::new().stroke(egui::Stroke::new(1.0, pal.line)).corner_radius(8).show(ui, |ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut conn.address_base, 0, tr("Commence à 0", "Starts at 0"));
                    ui.selectable_value(&mut conn.address_base, 1, tr("Commence à 1", "Starts at 1"));
                });
            });
        }, Some(tr("Convention Modbus : l'adresse saisie est envoyée telle quelle. Si les valeurs sont décalées d'un cran, essaie « Commence à 1 ».", "Modbus convention: the address you type is sent as is. If values are off by one, try “Starts at 1”.").to_string()));
    });
}

#[allow(dead_code)]
fn conn_editor(ui: &mut egui::Ui, conn: &mut Conn, ports: &[String]) {
    ui.horizontal(|ui| {
        ui.label(tr("Liaison :", "Link:"));
        ui.selectable_value(&mut conn.link, Link::Tcp, "Modbus TCP");
        ui.selectable_value(&mut conn.link, Link::RtuTcp, tr("RTU sur TCP", "RTU over TCP"));
        ui.selectable_value(&mut conn.link, Link::Serial, tr("Série RTU (RS-485)", "Serial RTU (RS-485)"));
    });
    ui.horizontal_wrapped(|ui| {
        if conn.link == Link::Serial {
            ui.label(tr("Port :", "Port:"));
            egui::ComboBox::from_id_salt("conn_port").selected_text(if conn.serial.is_empty() { "—".to_string() } else { conn.serial.clone() }).show_ui(ui, |ui| {
                for p in ports {
                    ui.selectable_value(&mut conn.serial, p.clone(), p);
                }
            });
            ui.add(egui::TextEdit::singleline(&mut conn.serial).desired_width(150.0).hint_text("COM3, /dev/ttyUSB0…"));
            ui.label(tr("Vitesse :", "Speed:"));
            ui.add(egui::DragValue::new(&mut conn.baud).range(1200..=921600));
            ui.label(tr("Parité :", "Parity:"));
            egui::ComboBox::from_id_salt("conn_parity").selected_text(conn.parity.label()).show_ui(ui, |ui| {
                ui.selectable_value(&mut conn.parity, ParityArg::None, tr("N (aucune)", "N (none)"));
                ui.selectable_value(&mut conn.parity, ParityArg::Even, tr("E (paire)", "E (even)"));
                ui.selectable_value(&mut conn.parity, ParityArg::Odd, tr("O (impaire)", "O (odd)"));
            });
        } else {
            ui.label(tr("Adresse IP :", "IP address:"));
            ui.add(egui::TextEdit::singleline(&mut conn.host).desired_width(150.0));
            ui.label(tr("Port :", "Port:"));
            ui.add(egui::DragValue::new(&mut conn.port).range(1..=65535));
        }
        ui.label(tr("Adresse esclave :", "Slave address:"));
        ui.add(egui::DragValue::new(&mut conn.unit).range(0..=255));
        ui.label(tr("Délai (ms) :", "Timeout (ms):"));
        ui.add(egui::DragValue::new(&mut conn.timeout_ms).range(100..=10000));
        ui.label(tr("Numérotation affichée :", "Displayed numbering:"));
        egui::ComboBox::from_id_salt("conn_base")
            .selected_text(if conn.address_base == 0 { "Base 0" } else { "Base 1" })
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut conn.address_base, 0, tr("Base 0 : premier registre = 0 (adresse sur le fil)", "Base 0: first register = 0 (address on the wire)"));
                ui.selectable_value(&mut conn.address_base, 1, tr("Base 1 : premier registre = 1 (comme un manuel, JBus)", "Base 1: first register = 1 (like a manual, JBus)"));
            })
            .response
            .on_hover_text(tr("À régler selon la numérotation du manuel de l'appareil. Si les valeurs lues semblent décalées d'un cran, essaie l'autre choix.", "Set it according to the numbering in the device manual. If the values read look shifted by one, try the other choice."));
    });
}

/// Décodage d'une liste de registres : choix du format, valeur attendue, et tableau de tous les formats.
fn decode_panel(ui: &mut egui::Ui, id: &str, regs: &[u16], st: &mut DecodeSettings) {
    ui.add_space(4.0);
    ui.label(format!("{} : {}", tr("Registres", "Registers"), regs.iter().map(|r| format!("{r:04X}")).collect::<Vec<_>>().join(" ")));
    ui.horizontal_wrapped(|ui| {
        ui.label(tr("Format :", "Format:"));
        egui::ComboBox::from_id_salt((id, "f")).selected_text(st.fmt.label()).show_ui(ui, |ui| {
            for f in DataFormat::ALL {
                ui.selectable_value(&mut st.fmt, f, f.label());
            }
        });
        ui.label(tr("Ordre :", "Order:"));
        egui::ComboBox::from_id_salt((id, "o")).selected_text(st.order.label()).show_ui(ui, |ui| {
            for o in ByteOrder::ALL {
                ui.selectable_value(&mut st.order, o, o.label());
            }
        });
        ui.label(tr("Commencer au registre :", "Start at register:"));
        ui.add(egui::DragValue::new(&mut st.skip).range(0..=regs.len().saturating_sub(1)));
        ui.label(tr("× échelle", "× scale"));
        ui.add(egui::DragValue::new(&mut st.scale).speed(0.01));
        ui.label(tr("+ décalage", "+ offset"));
        ui.add(egui::DragValue::new(&mut st.offset).speed(0.01));
    });
    let regs = &regs[st.skip.min(regs.len())..];
    let value = decode(regs, st.fmt, st.order);
    ui.horizontal(|ui| {
        ui.label(tr("Valeur attendue :", "Expected value:"));
        ui.add(egui::TextEdit::singleline(&mut st.expected).desired_width(130.0));
        ui.label(tr("± tolérance", "± tolerance"));
        ui.add(egui::DragValue::new(&mut st.tolerance).speed(0.001).min_decimals(0));
    });
    match &value {
        Err(e) => {
            ui.label(RichText::new(format!("✘ {e}")).color(red()));
        }
        Ok(v) => {
            let shown = v.as_f64().map(|x| Value::Num(x * st.scale + st.offset)).unwrap_or_else(|| v.clone());
            ui.horizontal(|ui| {
                ui.label(tr("Valeur lue :", "Value read:"));
                ui.label(RichText::new(shown.to_string()).size(20.0).strong());
                if !st.expected.trim().is_empty() {
                    let ver = compare(v, &st.expected, st.tolerance, st.scale, st.offset);
                    if ver.is_ok() {
                        ui.label(RichText::new(tr("✔ identique à la valeur attendue", "✔ identical to the expected value")).color(green()).strong());
                    } else {
                        ui.label(RichText::new(format!("✘ {}", ver.message())).color(red()).strong());
                    }
                }
            });
        }
    }
    ui.collapsing(tr("Tous les formats et ordres (la case verte correspond à la valeur attendue)", "All formats and orders (the green cell matches the expected value)"), |ui| {
        egui::Grid::new((id, "grid")).striped(true).show(ui, |ui| {
            ui.strong("Format");
            for o in ByteOrder::ALL {
                ui.strong(o.label());
            }
            ui.end_row();
            for f in DataFormat::ALL.iter().filter(|f| f.regs().map(|n| n <= regs.len()).unwrap_or(true)) {
                ui.label(f.label());
                for o in ByteOrder::ALL {
                    match decode(regs, *f, o) {
                        Ok(v) => {
                            let hit = !st.expected.trim().is_empty() && compare(&v, &st.expected, st.tolerance, st.scale, st.offset).is_ok();
                            let shown = v.as_f64().map(|x| Value::Num(x * st.scale + st.offset)).unwrap_or(v);
                            let t = RichText::new(shown.to_string()).monospace();
                            ui.label(if hit { t.color(Color32::WHITE).background_color(green()) } else { t });
                        }
                        Err(_) => {
                            ui.label("—");
                        }
                    }
                }
                ui.end_row();
            }
        });
    });
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        regbee::prefs::set_lang(self.prefs.lang);
        let ctx = ui.ctx().clone();
        style::sync(&ctx);
        self.poll();
        if let Some(id) = self.refresh_after_write.take() {
            if !self.live.as_ref().is_some_and(|l| !l.once) {
                self.start_live(&ctx, id, true);
            }
        }
        self.handle_shortcuts(&ctx);
        egui::Panel::top("menu").show(ui, |ui| self.menu_ui(ui));
        if self.journal_open {
            egui::Panel::bottom("journal").resizable(true).default_size(190.0).show(ui, |ui| self.journal_ui(ui));
        }
        let pal = style::pal();
        egui::Panel::bottom("status")
            .frame(egui::Frame::new().fill(pal.surface).stroke(egui::Stroke::new(1.0, pal.line)).inner_margin(egui::Margin::symmetric(14, 6)))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if self.scan_busy || self.explore_busy {
                        ui.spinner();
                    }
                    let (txt, col) = self.link_summary();
                    ui.label(RichText::new(format!("● {txt}")).small().family(style::semibold()).color(col));
                    if let Some(d) = self.selected.and_then(|id| self.rt.get(&id)).map(|r| &r.diag).filter(|d| d.unstable()) {
                        ui.label(RichText::new(format!("! {} : {} {} {}", tr("liaison instable", "unstable link"), d.fails(), tr("échecs sur", "failures out of"), d.win.len())).small().family(style::semibold()).color(red()));
                    }
                    let live_on = self.live.as_ref().is_some_and(|l| !l.once);
                    let (lt, lc) = if live_on { (format!("{} ({} s)", tr("vue en direct active", "live view on"), self.interval_s), green()) } else { (tr("vue en direct arrêtée", "live view stopped").to_string(), grey()) };
                    ui.label(RichText::new(lt).small().color(lc));
                    ui.label(RichText::new("|").small().color(grey()));
                    ui.label(RichText::new(&self.status).small().color(grey()));
                });
            });
        if self.side_open {
            egui::Panel::left("devices")
                .default_size(290.0)
                .frame(egui::Frame::new().fill(style::pal().surface).inner_margin(egui::Margin::same(12)).stroke(egui::Stroke::new(1.0, style::pal().line)))
                .show(ui, |ui| self.list_ui(ui, &ctx));
        }
        egui::CentralPanel::default_margins().show(ui, |ui| self.device_ui(ui, &ctx));
        self.dialogs(&ctx);
        self.help_windows(&ctx);
        self.maybe_save(&ctx);
    }
}

fn main() -> eframe::Result<()> {
    let start_host = std::env::args().nth(1);
    let prefs = Prefs::load();
    let mut viewport = egui::ViewportBuilder::default().with_inner_size([1280.0, 760.0]).with_title("Regbee");
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../../assets/icon/regbee-icon-128.png")) {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    eframe::run_native(
        "Regbee",
        options,
        Box::new(move |cc| {
            style::install(&cc.egui_ctx);
            let app = App::new(start_host, prefs);
            app.apply_theme(&cc.egui_ctx);
            Ok(Box::new(app))
        }),
    )
}
