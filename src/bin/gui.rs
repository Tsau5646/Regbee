//! Regbee window: device list, each device's exchange table, live view.

// Windows: a GUI app, no console window behind it (debug builds keep it for the logs).
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use eframe::egui::{self, Color32, Key, KeyboardShortcut, Modifiers, RichText};
use regbee::prefs::{colon, quoted, tr, Lang, Prefs, Theme, UiMode};
use regbee::decode::*;
use regbee::history::{self, History};
use regbee::probe::{probe, ProbeOptions};
use regbee::profile::Profile;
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
#[path = "../gui/select.rs"]
mod select;
#[path = "../gui/table.rs"]
mod table;
#[path = "../gui/view.rs"]
mod view;
#[path = "../gui/help.rs"]
mod help;
#[path = "../gui/explore.rs"]
mod explore;
#[path = "../gui/oswin.rs"]
mod oswin;
use oswin::OsWindow;
#[path = "../gui/aqua.rs"]
mod aqua;
#[path = "../gui/bits.rs"]
mod bits;
#[path = "../gui/finder.rs"]
mod finder;
#[path = "../gui/profiles.rs"]
mod profiles;
#[path = "../gui/trend.rs"]
mod trend;
#[path = "../gui/system.rs"]
mod system;
#[path = "../gui/preview.rs"]
mod preview;
use aqua::{AquaUi, Gel};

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


// Shortcuts: `COMMAND` is ⌘ on macOS, Ctrl on Windows and Linux (egui maps it).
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

// ------------------------------------------------------------------ runtime state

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

/// Serial character format: data bits, parity, stop bits,
/// plus shortcuts to the common formats (8N1, 8E1, 8O1, 8N2).
fn serial_format_ui(ui: &mut egui::Ui, conn: &mut Conn, salt: (&str, u64)) {
    ui.horizontal(|ui| {
        egui::ComboBox::from_id_salt(("sf_data", salt)).width(70.0).selected_text(format!("{} bits", conn.data_bits)).show_ui(ui, |ui| {
            ui.choice_value(&mut conn.data_bits, 8, tr("8 bits (Modbus RTU)", "8 bits (Modbus RTU)"));
            ui.choice_value(&mut conn.data_bits, 7, tr("7 bits (hors norme RTU)", "7 bits (not RTU standard)"));
        }).response.on_hover_text(tr("Bits de données", "Data bits"));
        let par = |p: ParityArg| match p {
            ParityArg::None => tr("aucune", "none"),
            ParityArg::Even => tr("paire", "even"),
            ParityArg::Odd => tr("impaire", "odd"),
        };
        egui::ComboBox::from_id_salt(("sf_par", salt)).width(80.0).selected_text(par(conn.parity)).show_ui(ui, |ui| {
            for p in [ParityArg::None, ParityArg::Even, ParityArg::Odd] {
                ui.choice_value(&mut conn.parity, p, par(p));
            }
        }).response.on_hover_text(tr("Parité", "Parity"));
        egui::ComboBox::from_id_salt(("sf_stop", salt)).width(70.0).selected_text(format!("{} stop", conn.stop_bits)).show_ui(ui, |ui| {
            ui.choice_value(&mut conn.stop_bits, 1, tr("1 bit d'arrêt", "1 stop bit"));
            ui.choice_value(&mut conn.stop_bits, 2, tr("2 bits d'arrêt", "2 stop bits"));
        }).response.on_hover_text(tr("Bits d'arrêt", "Stop bits"));
    });
    ui.horizontal(|ui| {
        ui.label(RichText::new(tr("Courants :", "Common:")).small().color(grey()));
        for (p, s, name) in [(ParityArg::None, 1u8, "8N1"), (ParityArg::Even, 1, "8E1"), (ParityArg::Odd, 1, "8O1"), (ParityArg::None, 2, "8N2")] {
            let on = conn.data_bits == 8 && conn.parity == p && conn.stop_bits == s;
            let g = Gel::new(name).small();
            if ui.add(if on { g.primary() } else { g }).clicked() {
                conn.data_bits = 8;
                conn.parity = p;
                conn.stop_bits = s;
            }
        }
    });
}

/// Link diagnostic counters (since the live view started or the last reset).
#[derive(Default)]
struct Diag {
    cycles: u64,
    /// Reconnections after the link was lost during the live view.
    reconnects: u64,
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
    /// Outcome of the last 20 requests (true = answered), most recent last.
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
    /// Unstable link: more than 2 failures in the last 20 requests (clears by itself).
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
    /// Values read, for the curves.
    history: History,
}

struct LiveData {
    results: Vec<CheckResult>,
    /// Numbers to plot, tied to the rows that were actually read.
    samples: Vec<(history::Key, Option<f64>)>,
    cycle_ms: f64,
    connect_ms: Option<f64>,
    /// True if this connection replaces one lost during the same reading session
    /// (the first connection of a "Read once" or of a live view is not a reconnection).
    reconnected: bool,
}

/// One step of the connection test in the add-device wizard.
#[derive(Clone)]
struct WizTest {
    /// Some(true) = passed, Some(false) = failed, None = not tested.
    ok: Option<bool>,
    label: String,
    detail: String,
}

/// Tests a link step by step: port or network open, device answers, valid frame.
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
        return skipped(1, vec![t(Some(false), l1, format!("{}{} {}", if conn.serial.is_empty() { "—" } else { &conn.serial }, colon(), tr("introuvable", "not found")))]);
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
    Ping(u64, Result<f64, String>),
    Live(u64, Result<LiveData, String>),
    Peek(Peek),
    LiveStopped(u64),
    /// Table scan finished: report, re-reads, number of addresses requested per zone.
    Explored(u64, Result<(regbee::probe::Report, Vec<explore::Pass>, u32), String>),
    /// Re-read finished: values read, blocks skipped.
    Reread(u64, Result<(explore::Pass, u32), String>),
    ExploreProgress(String),
    Log(u64, Exchange),
    /// Write finished: steps taken.
    Written(u64, Vec<wr::Step>),
}

/// Write dialog (or just unlocking when `check` is empty).
struct WriteDlg {
    dev: u64,
    check: Option<Check>,
    text: String,
    gate: String,
    verify: bool,
    reversible: bool,
    steps: Option<Vec<wr::Step>>,
    busy: bool,
    /// Opened by clicking a bit: just a yes / no question, closed once written.
    quick: bool,
}

/// Word to type to enable writing on a device.
const WRITE_WORD: &str = "Regbee";

/// One exchange log entry.
struct JEntry {
    dev: String,
    ex: Exchange,
}

const JOURNAL_MAX: usize = 1000;

/// Row pinned for comparison: (device, zone, wire address).
type PinKey = (u64, String, u16, Option<u8>);

/// Identity of a row for the comparison: several rows may follow bits of one register.
fn pin_key(dev: u64, c: &Check) -> PinKey {
    (dev, c.zone.clone(), c.address, c.single_bit())
}

fn pinned_row(c: &Check, k: &PinKey) -> bool {
    c.zone == k.1 && c.address == k.2 && c.single_bit() == k.3
}

/// Snapshot: values shown when "Freeze" was pressed.
struct Snap {
    at: std::time::SystemTime,
    vals: HashMap<PinKey, String>,
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02X}")).collect::<Vec<_>>().join(" ")
}

/// UTC time "hh:mm:ss.mmm" of an exchange.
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

/// Hooks the log to a client: each exchange is sent to the UI.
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
    /// Extra registers to read for the readings window: (zone, address).
    peek: Arc<Mutex<Option<(String, u16)>>>,
}

/// Registers read from a row's address for the readings window, so that a 16-bit row can still
/// be looked at as 32 or 64 bits.
struct Peek {
    dev: u64,
    zone: String,
    address: u16,
    /// Empty while the read is running or if it failed.
    regs: Vec<u16>,
    error: Option<String>,
}

/// Reads 4 registers, or fewer if the device refuses the following ones.
fn read_ahead(c: &mut Client, dev: u64, zone: &str, address: u16) -> Peek {
    let fc = if zone.starts_with("in") { regbee::protocol::FC_READ_INPUT } else { regbee::protocol::FC_READ_HOLDING };
    let mut error = None;
    for n in [4u16, 2, 1] {
        if address.checked_add(n - 1).is_none() {
            continue;
        }
        match c.read_regs(fc, address, n) {
            Ok(regs) => return Peek { dev, zone: zone.into(), address, regs, error: None },
            Err(e) => error = Some(e.to_string()),
        }
    }
    Peek { dev, zone: zone.into(), address, regs: vec![], error }
}

enum Confirm {
    DeleteDevice(u64),
    DeleteRows(u64, std::collections::BTreeSet<usize>),
    NewProject,
}

/// Side panel: everything about the row clicked, or about the link.
#[derive(Clone, Copy, PartialEq)]
enum Side {
    Row,
    Link,
}

/// Is this a value a sensor or a counter could give? Only used to grey out the other readings.
fn plausible(v: &Value) -> bool {
    let x = match v {
        Value::Num(x) => x.abs(),
        Value::Int(i) => i.unsigned_abs() as f64,
        Value::Text(_) => return true,
    };
    x == 0.0 || (1e-3..=1e7).contains(&x)
}

/// "0.3 ms" for very short times, "42 ms" otherwise.
fn fmt_ms(x: f64) -> String {
    if x < 10.0 {
        format!("{x:.1} ms")
    } else {
        format!("{x:.0} ms")
    }
}

/// Last 20 requests, one honeycomb cell each, the most recent on the right.
fn quality_cells(ui: &mut egui::Ui, d: &Diag, size: f32) -> egui::Response {
    let step = size + 1.5;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(Diag::WIN as f32 * step, size + 3.0), egui::Sense::hover());
    let pad = Diag::WIN - d.win.len();
    for i in 0..Diag::WIN {
        let c = if i < pad { style::pal().line } else if d.win[i - pad] { style::ok() } else { style::bad() };
        ui.painter().add(aqua::cell_shape(rect.left_center() + egui::vec2((i as f32 + 0.5) * step, 0.0), size - 1.0, c));
    }
    resp.on_hover_text(tr("20 dernières requêtes (la plus récente à droite). Alerte si plus de 2 échecs ; elle se lève toute seule quand la fenêtre redevient propre.", "Last 20 requests (most recent on the right). Alert if more than 2 failures; it clears by itself when the window is clean again."))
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

/// Shared with the live thread: rows, interval, stop flag, extra registers to read.
type LiveShared = (Arc<Mutex<Vec<Check>>>, Arc<AtomicU64>, Arc<AtomicBool>, Arc<Mutex<Option<(String, u16)>>>);

/// Repeated reading of a device table (live view).
fn live_loop(conn: Conn, id: u64, l: LiveShared, once: bool, tx: Sender<Msg>, ctx: egui::Context) {
    let (checks, interval, stop, peek) = l;
    let mut client: Option<Client> = None;
    let mut connect_ms: Option<f64> = None;
    let mut was_connected = false;
    let mut reconnected = false;
    'outer: while !stop.load(Ordering::Relaxed) {
        if client.is_none() {
            let t = Instant::now();
            match conn.connect() {
                Ok(mut c) => {
                    attach_log(&mut c, id, &tx, &ctx);
                    client = Some(c);
                    connect_ms = Some(t.elapsed().as_secs_f64() * 1000.0);
                    reconnected = was_connected;
                    was_connected = true;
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
        let ahead = peek.lock().unwrap().clone();
        if let Some((zone, address)) = ahead {
            let _ = tx.send(Msg::Peek(read_ahead(client.as_mut().unwrap(), id, &zone, address)));
        }
        // No answer at all: reconnect on the next cycle.
        if !res.is_empty() && !res.iter().any(responded) {
            client = None;
        }
        let cycle_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let samples = history::samples(&list, &res);
        let _ = tx.send(Msg::Live(id, Ok(LiveData { results: res, samples, cycle_ms, connect_ms: connect_ms.take(), reconnected: std::mem::take(&mut reconnected) })));
        ctx.request_repaint();
        if once {
            break;
        }
        sleep_or_stop(&stop, interval.load(Ordering::Relaxed));
    }
    let _ = tx.send(Msg::LiveStopped(id));
    ctx.request_repaint();
}

/// Waits `d` while staying interruptible; pausing suspends the wait. `false` if a stop is requested.
fn wait_interruptible(ctl: &regbee::probe::ProbeControl, d: Duration) -> bool {
    let t = Instant::now();
    while t.elapsed() < d || ctl.pause.load(Ordering::Relaxed) {
        if ctl.cancel.load(Ordering::Relaxed) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    !ctl.cancel.load(Ordering::Relaxed)
}

/// One re-read of all ranges; returns the values per zone and the number of skipped blocks.
fn reread_pass(c: &mut Client, ranges: &[(regbee::probe::Zone, Vec<(u16, u16)>)], delay: Duration, ctl: &regbee::probe::ProbeControl) -> (explore::Pass, u32) {
    let mut pass = Vec::new();
    let mut failed = 0;
    for (zone, r) in ranges {
        let (m, f) = regbee::probe::reread(c, *zone, r, delay, Some(ctl), &mut |n| {
            ctl.done.fetch_add(n, Ordering::Relaxed);
        });
        failed += f;
        pass.push((*zone, m));
    }
    (pass, failed)
}

fn new_check(n: usize) -> Check {
    Check { name: format!("{} {n}", tr("Ligne", "Row")), zone: "holding".into(), address: 0, format: DataFormat::U16, order: ByteOrder::Abcd, count: None, scale: 1.0, offset: 0.0, group: String::new(), addr_style: Default::default(), unit: String::new(), bits: false, bit: None }
}

/// Settings of the frame decoder / hex ⇄ decimal converter.
struct DecodeSettings {
    /// Direction: decimal → hex (otherwise hex → decimal).
    dec2hex: bool,
    bits: u32,
    kind: regbee::conv::NumKind,
    order: ByteOrder,
    scale: f64,
    offset: f64,
    /// Input for decimal → hex.
    dec_text: String,
    expected: String,
    tolerance: f64,
    /// Index of the first register to decode in a frame.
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
    // windows
    scan_open: bool,
    finder: finder::FinderState,
    serial_ports: Vec<String>,
    port_labels: std::collections::HashMap<String, String>,
    add_open: bool,
    wiz_step: u8,
    wiz_tests: Option<Vec<WizTest>>,
    wiz_busy: bool,
    add_name: String,
    add_conn: Conn,
    explore: Option<u64>,
    /// "Scan the table" window: settings, running scan and results to tick.
    ex: explore::ExploreState,
    profiles: profiles::State,
    /// Enlarged curve: (device, series).
    trend_dlg: Option<(u64, history::Key)>,
    hex_open: bool,
    hex: String,
    hex_dec: DecodeSettings,
    prefs: Prefs,
    side_open: bool,
    /// Side panel shown, and what it is about.
    side: Option<Side>,
    /// Delete the row of the side panel (done with the table, where it can be undone).
    del_row: Option<(u64, usize)>,
    /// Read the registers after the row even without the live view (asked by a button).
    peek_ask: bool,
    page: preview::Page,
    preview: preview::State,
    /// Desktop settings (accent, dark), read again in a thread when the window gets the focus.
    desktop: Arc<Mutex<system::Desktop>>,
    os: style::Os,
    look: Option<style::Pal>,
    focused: bool,
    edit_conn: bool,
    keys_open: bool,
    help_open: bool,
    help: help::HelpState,
    about_open: bool,
    /// "Export a report" window: (device, format 0 = CSV, 1 = JSON, 2 = text).
    report_dlg: Option<(u64, u8)>,
    /// Before / after comparison (for the session only, nothing is saved).
    pins: Vec<PinKey>,
    snap: Option<Snap>,
    cmp_open: bool,
    /// Selected rows of the table shown, the "select by" form and the deletions that can be undone.
    sel: select::Selection,
    criteria: select::Criteria,
    undo: Vec<select::Removed>,
    /// How the table is shown: sort, group bands, folded (device, group).
    sort: Option<(view::SortBy, bool)>,
    grouped: bool,
    folded: HashSet<(u64, String)>,
    /// Lines on screen, recomputed only when what they depend on changes (not with the values:
    /// rows must not jump under the pointer).
    lines: (u64, Vec<view::Line>),
    /// Devices with writing enabled (for the session only, turned off when the project closes).
    write_on: HashSet<u64>,
    write_dlg: Option<WriteDlg>,
    raw_dlg: Option<(u64, usize)>,
    /// Extra registers shown in the readings window.
    peek: Option<Peek>,
    refresh_after_write: Option<u64>,
    /// Incremented to reset the column widths.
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
                Err(e) => (Project::default(), format!("{} ({e}){} {}", tr("Sauvegarde automatique illisible", "Unreadable autosave"), colon(), tr("liste vide.", "empty list."))),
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
            sel: Default::default(),
            criteria: Default::default(),
            undo: vec![],
            sort: None,
            grouped: false,
            folded: Default::default(),
            lines: (0, vec![]),
            scan_open: false,
            finder: finder::FinderState::default(),
            serial_ports: ports,
            port_labels: serial_port_labels(),
            add_open: false,
            wiz_step: 1,
            wiz_tests: None,
            wiz_busy: false,
            add_name: String::new(),
            add_conn,
            explore: None,
            ex: explore::ExploreState::default(),
            profiles: Default::default(),
            trend_dlg: None,
            hex_open: false,
            hex: "00 01 00 00 00 07 11 03 04 42 F6 E9 79".into(),
            hex_dec: DecodeSettings { dec2hex: false, bits: 32, kind: regbee::conv::NumKind::Float, order: ByteOrder::Abcd, scale: 1.0, offset: 0.0, dec_text: String::new(), expected: String::new(), tolerance: 0.001, skip: 0 },
            prefs,
            side_open: true,
            side: None,
            peek_ask: false,
            del_row: None,
            page: Default::default(),
            preview: Default::default(),
            desktop: Arc::new(Mutex::new(system::read())),
            os: system::os(),
            look: None,
            focused: true,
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
            peek: None,
            refresh_after_write: None,
            width_gen: 0,
        }
    }

    /// French or English text, per the chosen language.
    fn t<'a>(&self, fr: &'a str, en: &'a str) -> &'a str {
        self.prefs.lang.pick(fr, en)
    }

    /// Puts the right palette in use; called every frame, does nothing while nothing changes.
    fn apply_theme(&mut self, ctx: &egui::Context) {
        let focused = ctx.input(|i| i.focused);
        if focused && !self.focused {
            // the accent or the appearance may have been changed in the system settings meanwhile
            let (desktop, ctx) = (self.desktop.clone(), ctx.clone());
            std::thread::spawn(move || {
                let d = system::read();
                *desktop.lock().unwrap() = d;
                ctx.request_repaint();
            });
        }
        self.focused = focused;
        let desktop = *self.desktop.lock().unwrap();
        let dark = match self.prefs.theme {
            Theme::Light => false,
            Theme::Dark => true,
            Theme::System => desktop.dark.or(ctx.system_theme().map(|t| t == egui::Theme::Dark)).unwrap_or(false),
        };
        let pal = style::palette(self.os, dark, desktop.accent);
        if self.look != Some(pal) {
            self.look = Some(pal);
            style::apply(ctx, pal, self.prefs.theme == Theme::System);
        }
    }

    fn set_prefs(&mut self, ctx: &egui::Context, lang: Lang, theme: Theme) {
        self.prefs.lang = lang;
        self.prefs.theme = theme;
        self.prefs.save();
        self.look = None;
        self.apply_theme(ctx);
    }

    /// Starts or stops the live view of the selected device.
    fn toggle_live(&mut self, ctx: &egui::Context) {
        let Some(id) = self.selected else { return };
        if self.live.as_ref().is_some_and(|l| !l.once && l.dev == id) {
            self.stop_live();
        } else {
            self.start_live(ctx, id, false);
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        // Shortcuts with Shift are checked first.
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
                self.status = format!("{} {e}", tr("Sauvegarde automatique impossible :", "Autosave failed:"));
            }
        }
        self.dirty = false;
        self.last_save = Instant::now();
    }

    // ------------------------------------------------------------ worker thread messages
    fn poll(&mut self) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Written(id, steps) => {
                    let ok = steps.iter().all(|s| s.ok);
                    let broadcast = self.project.device(id).is_some_and(|d| d.conn.is_broadcast());
                    self.status = if ok && broadcast { tr("Écriture diffusée, sans confirmation possible.", "Write broadcast, no confirmation possible.").into() } else if ok { tr("Écriture effectuée et vérifiée.", "Write done and verified.").into() } else { tr("Écriture : voir le détail dans la fenêtre (étape en échec).", "Write: see the details in the window (a step failed).").into() };
                    if ok && self.write_dlg.as_ref().is_some_and(|d| d.dev == id && d.quick) {
                        self.write_dlg = None;
                    } else if let Some(d) = self.write_dlg.as_mut().filter(|d| d.dev == id) {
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
                Msg::WizTested(v) => {
                    self.wiz_busy = false;
                    self.wiz_tests = Some(v);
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
                            rt.history.record(history::now(), &data.samples);
                            let d = &mut rt.diag;
                            d.cycles += 1;
                            if data.connect_ms.is_some() {
                                d.connect_ms = data.connect_ms;
                            }
                            if data.reconnected {
                                d.reconnects += 1;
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
                                    d.last_error = Some((r.detail.trim_start_matches("lecture impossible : ").trim_start_matches("read failed: ").to_string(), Instant::now()));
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
                            rt.history.cut(history::now());
                            rt.status = Some(Status::Offline);
                            rt.diag.conn_errors += 1;
                            rt.diag.last_error = Some((e.clone(), Instant::now()));
                            rt.error = Some(e);
                            rt.results.clear();
                        }
                    }
                }
                Msg::Peek(p) => {
                    // ignore an answer that arrives after the window moved on or closed
                    if self.raw_dlg.is_some_and(|(id, _)| id == p.dev) {
                        self.peek = Some(p);
                    }
                }
                Msg::LiveStopped(id) => {
                    if self.live.as_ref().map(|l| l.dev == id && l.once).unwrap_or(false) {
                        self.live = None;
                    }
                }
                Msg::Explored(id, r) => match r {
                    Ok((report, passes, span)) => {
                        let table = self.project.device(id).map(|d| d.table.clone()).unwrap_or_default();
                        self.ex.finish(id, &report, &passes, span, &table);
                        // compare with the profiles shipped with Regbee (never the user's own)
                        let base = self.project.device(id).map(|d| d.conn.address_base.min(1) as u32).unwrap_or(0);
                        let from = self.ex.from.max(base) - base;
                        let range = (from as u16, (from + span.saturating_sub(1)).min(65535) as u16);
                        let identity: Vec<String> = report.device_id.iter().flatten().map(|o| o.value.clone()).collect();
                        self.ex.recognize(&regbee::official::profiles(), range, &identity);
                        let partial = report.zones.iter().any(|z| !z.complete);
                        self.status = if partial {
                            tr("Scan incomplet : coche ce qui t'intéresse dans la liste.", "Scan incomplete: tick what you want in the list.").into()
                        } else {
                            tr("Scan terminé : coche ce qui t'intéresse dans la liste.", "Scan finished: tick what you want in the list.").into()
                        };
                    }
                    Err(e) => {
                        self.ex.fail();
                        self.status = format!("{} {e}", tr("Scan impossible :", "Scan failed:"));
                    }
                },
                Msg::Reread(id, r) => match r {
                    // another device's results are shown by now: this re-read no longer applies
                    Ok(_) if self.ex.result_dev != Some(id) => self.ex.fail(),
                    Ok((pass, failed)) => {
                        self.ex.finish_reread(&pass, failed);
                        let changed = self.ex.items.iter().filter(|i| i.changed_last).count();
                        self.status = format!("{} {changed} {}", tr("Relecture :", "Read again:"), tr("valeur(s) ont changé depuis la lecture précédente.", "value(s) changed since the previous read."));
                    }
                    Err(e) => {
                        self.ex.fail();
                        self.status = format!("{} {e}", tr("Relecture impossible :", "Read failed:"));
                    }
                },
                Msg::ExploreProgress(p) => {
                    if self.ex.running {
                        self.ex.message = p;
                    }
                }
            }
        }
    }

    /// Adds rows to the table (skipping those already there: same zone and address).
    fn append_rows(&mut self, id: u64, rows: Vec<Check>) -> usize {
        let mut added = 0;
        if let Some(d) = self.project.device_mut(id) {
            for r in rows {
                if !d.table.iter().any(|c| c.zone == r.zone && c.address == r.address && c.single_bit() == r.single_bit()) {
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

    fn apply_profile(&mut self, p: &Profile) {
        let Some(id) = self.selected else { return };
        let Some(d) = self.project.device_mut(id) else { return };
        let done = p.apply(d);
        let n = d.table.len();
        if let Some(rt) = self.rt.get_mut(&id) {
            if rt.results.len() != n {
                rt.results.clear();
            }
        }
        self.sync_live();
        self.mark_dirty();
        self.status = format!("{} {}{} {} {}", tr("Profil", "Profile"), quoted(&p.name), colon(), done.added.len(), tr("ligne(s) ajoutée(s).", "row(s) added."));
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
        // a curve only joins the points of one reading session
        if let Some(rt) = self.rt.get_mut(&id) {
            rt.history.cut(history::now());
        }
        let l = Live { dev: id, once, stop: Arc::new(AtomicBool::new(false)), checks: Arc::new(Mutex::new(table)), interval_ms: Arc::new(AtomicU64::new((self.interval_s * 1000.0) as u64)), peek: Default::default() };
        let shared = (l.checks.clone(), l.interval_ms.clone(), l.stop.clone(), l.peek.clone());
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || live_loop(conn, id, shared, once, tx, ctx));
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
            // One thread for all serial devices: opening the same port twice at once would fail.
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
        let conn = d.conn.clone();
        // Tables keep wire addresses: the range typed (as displayed) is converted to base 0.
        let base = conn.address_base.min(1) as u32;
        let from = self.ex.from.max(base) - base;
        let to = self.ex.to.max(self.ex.from).max(base) - base;
        let zones = self.ex.chosen_zones();
        if zones.is_empty() {
            return;
        }
        let ctl = Arc::new(regbee::probe::ProbeControl::default());
        self.ex.begin(ctl.clone());
        let span = to - from + 1;
        let (reads, interval) = (self.ex.reads.max(1), Duration::from_secs_f64(self.ex.interval_s.max(0.2)));
        let delay = Duration::from_millis(self.ex.delay_ms);
        let opt = ProbeOptions {
            start_address: from,
            max_address: (to + 1).min(65536),
            delay: Duration::from_millis(self.ex.delay_ms),
            zones,
            allow_write: false,
            granularity: if self.ex.fast { 8 } else { 1 },
            control: Some(ctl.clone()),
        };
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let tx2 = tx.clone();
            let ctx2 = ctx.clone();
            let r = conn.connect().map(|mut c| {
                attach_log(&mut c, id, &tx2, &ctx2);
                let (tx3, ctx3) = (tx2.clone(), ctx2.clone());
                let progress = move |m: &str| {
                    let _ = tx3.send(Msg::ExploreProgress(m.to_string()));
                    ctx3.request_repaint();
                };
                let mut progress = progress;
                let report = probe(&mut c, &conn.label(), &opt, &mut progress);
                // Re-reads of the ranges found, to see what changes (phase 2 of the progress bar).
                let ranges: Vec<(regbee::probe::Zone, Vec<(u16, u16)>)> = report
                    .zones
                    .iter()
                    .filter_map(|z| regbee::probe::Zone::from_name(z.zone).map(|zone| (zone, z.ranges.iter().map(|r| (r.start, r.end)).collect())))
                    .collect();
                let count: u32 = ranges.iter().flat_map(|(_, r)| r).map(|(a, b)| (*b as u32) - (*a as u32) + 1).sum();
                let mut passes = Vec::new();
                if count > 0 && reads > 1 {
                    ctl.done.store(0, Ordering::Relaxed);
                    ctl.total.store(count * (reads - 1), Ordering::Relaxed);
                    for k in 1..reads {
                        if !wait_interruptible(&ctl, interval) {
                            break;
                        }
                        progress(&format!("{} {}/{}…", tr("relecture", "re-read"), k, reads - 1));
                        passes.push(reread_pass(&mut c, &ranges, delay, &ctl).0);
                        if ctl.cancel.load(Ordering::Relaxed) {
                            break;
                        }
                    }
                }
                (report, passes, span)
            });
            let _ = tx.send(Msg::Explored(id, r));
            ctx.request_repaint();
        });
    }

    /// Re-reads once the addresses found by the last scan.
    fn start_reread(&mut self, ctx: &egui::Context, id: u64) {
        let Some(d) = self.project.device(id) else { return };
        let conn = d.conn.clone();
        let ranges = self.ex.ranges.clone();
        let delay = Duration::from_millis(self.ex.delay_ms);
        let ctl = Arc::new(regbee::probe::ProbeControl::default());
        ctl.total.store(self.ex.reread_count(), Ordering::Relaxed);
        self.ex.begin_reread(ctl.clone());
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let r = conn.connect().map(|mut c| {
                attach_log(&mut c, id, &tx, &ctx);
                reread_pass(&mut c, &ranges, delay, &ctl)
            });
            let _ = tx.send(Msg::Reread(id, r));
            ctx.request_repaint();
        });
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
                // device numbers start again in another project
                self.undo.clear();
                self.sel = Default::default();
                self.rt.clear();
                self.project_file = Some(path.clone());
                self.mark_dirty();
                self.status = format!("{} {}", tr("Projet ouvert :", "Project opened:"), path.display());
            }
            Err(e) => self.status = format!("{} {e}", tr("Ouverture impossible :", "Cannot open:")),
        }
    }

    fn save_project_as(&mut self) {
        let Some(path) = rfd::FileDialog::new().add_filter(tr("Projet regbee", "Regbee project"), &["json"]).set_file_name(tr("projet-modbus.json", "modbus-project.json")).save_file() else { return };
        self.status = match self.project.save(&path) {
            Ok(()) => {
                self.project_file = Some(path.clone());
                format!("{} {}", tr("Projet enregistré :", "Project saved:"), path.display())
            }
            Err(e) => format!("{} {e}", tr("Enregistrement impossible :", "Cannot save:")),
        };
    }

    fn import_csv_for(&mut self, id: u64) {
        let Some(path) = rfd::FileDialog::new().add_filter("Table (CSV)", &["csv", "txt", "tsv"]).pick_file() else { return };
        let text = match std::fs::read(&path) {
            Ok(b) => String::from_utf8(b.clone()).unwrap_or_else(|_| b.iter().map(|&c| c as char).collect()), // not UTF-8: Latin-1, as exported by Excel
            Err(e) => {
                self.status = format!("{} {e}", tr("Lecture impossible :", "Cannot read:"));
                return;
            }
        };
        match import_csv(&text) {
            Ok(rows) => {
                let n = rows.len();
                let added = self.append_rows(id, rows);
                self.status = format!("{} {added} {}{}.", tr("Import CSV :", "CSV import:"), tr("ligne(s) ajoutée(s)", "row(s) added"), if added < n { format!(", {} {}", n - added, tr("ignorée(s) (adresse déjà présente)", "skipped (address already present)")) } else { String::new() });
            }
            Err(e) => self.status = format!("{} {e}", tr("Import CSV impossible :", "CSV import failed:")),
        }
    }

    fn export_report_for(&mut self, id: u64) {
        self.report_dlg = Some((id, 0));
    }

    /// Writes the report in the chosen format; the file extension follows the format.
    fn save_report(&mut self, id: u64, fmt: u8) {
        let Some(d) = self.project.device(id) else { return };
        let results = self.rt.get(&id).map(|r| r.results.clone()).unwrap_or_default();
        let rep = report::build(d, &results, std::time::SystemTime::now());
        let (ext, label) = [("csv", "CSV"), ("json", "JSON"), ("txt", tr("Texte", "Text"))][fmt as usize];
        let name = format!("{}-{}.{ext}", d.name.replace(['/', '\\', ':', ' '], "_"), tr("rapport", "report"));
        let Some(path) = rfd::FileDialog::new().add_filter(label, &[ext]).set_file_name(name).save_file() else { return };
        let path = path.with_extension(ext);
        let body = match fmt {
            1 => rep.to_json(),
            2 => rep.to_text(),
            _ => rep.to_csv(),
        };
        self.status = match std::fs::write(&path, body) {
            Ok(()) => format!("{} {}", tr("Rapport exporté :", "Report exported:"), path.display()),
            Err(e) => format!("{} {e}", tr("Export impossible :", "Export failed:")),
        };
    }

    /// Latest displayed value of a row (if the last read succeeded).
    fn current_value(&self, key: &PinKey) -> Option<String> {
        let d = self.project.device(key.0)?;
        let i = d.table.iter().position(|c| pinned_row(c, key))?;
        let r = self.rt.get(&key.0)?.results.get(i)?;
        if r.ok { r.value.clone() } else { None }
    }

    fn row_name(&self, key: &PinKey) -> Option<(String, String, String)> {
        let d = self.project.device(key.0)?;
        let c = d.table.iter().find(|c| pinned_row(c, key))?;
        Some((d.name.clone(), c.name.clone(), c.unit.clone()))
    }

    fn freeze(&mut self) {
        let vals: HashMap<PinKey, String> = self.pins.iter().filter_map(|k| self.current_value(k).map(|v| (k.clone(), v))).collect();
        self.status = format!("{} {} {}", tr("Valeurs figées :", "Values frozen:"), vals.len(), tr("ligne(s)", "row(s)"));
        self.snap = Some(Snap { at: std::time::SystemTime::now(), vals });
    }

    /// Re-reads, one after the other, the devices that have pinned rows.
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
                let l = (Arc::new(Mutex::new(table)), Arc::new(AtomicU64::new(1000)), Arc::new(AtomicBool::new(false)), Default::default());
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
                            Some(d) => format!("{}{}", compare::fmt_signed(d.abs), d.pct.map(|p| format!(" ({}{})", compare::fmt_signed((p * 10.0).round() / 10.0), tr(" %", "%"))).unwrap_or_default()),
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
            None => t("Aucun point figé : sélectionne des lignes dans la table puis « Comparer avant / après », ensuite « Figer ».", "No frozen point: select rows in the table and use “Compare before / after”, then press “Freeze”.").to_string(),
        };
        OsWindow::new(t("Comparer avant / après", "Compare before / after")).open(&mut open).default_width(680.0).show(ctx, |ui| {
            ui.label(RichText::new(info).color(grey()));
            ui.add_space(4.0);
            // two fixed rows: act, then clear (a single row overflowed or wrapped
            // the last button word by word in a narrow window)
            ui.horizontal(|ui| {
                do_freeze = ui.add_enabled(!self.pins.is_empty(), Gel::new(t("Figer les valeurs", "Freeze the values")).primary()).clicked();
                do_read = ui.add_enabled(!self.pins.is_empty(), Gel::new(t("Relire les appareils", "Read the devices again"))).clicked();
            });
            ui.horizontal(|ui| {
                do_clear_snap = ui.add_enabled(self.snap.is_some(), Gel::new(t("Effacer le point figé", "Clear the frozen point"))).clicked();
                do_clear_pins = ui.add_enabled(!self.pins.is_empty(), Gel::new(t("Vider la sélection", "Clear selection"))).clicked();
            });
            ui.collapsing(t("+ Ajouter des lignes", "+ Add rows"), |ui| {
                ui.label(RichText::new(t("Coche les lignes à comparer, sur un ou plusieurs appareils.", "Tick the rows to compare, on one or several devices.")).small().color(grey()));
                egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                    for d in &self.project.devices {
                        ui.collapsing(d.name.clone(), |ui| {
                            for c in &d.table {
                                let key = pin_key(d.id, c);
                                let mut on = self.pins.contains(&key);
                                if ui.gel_check(&mut on, &c.name).changed() {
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
                ui.label(RichText::new(t("Rien à comparer. Utilise « + Ajouter des lignes » ou sélectionne-les dans la table.", "Nothing to compare. Use “+ Add rows” or select them in the table.")).color(grey()));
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

    /// Readings of a row: raw registers and all their interpretations.
    /// Keeps the extra registers of the readings window up to date: through the live view if it
    /// runs (a serial port can only be opened once), with a single read otherwise.
    fn sync_peek(&mut self, ctx: &egui::Context, target: Option<(u64, String, u16)>) {
        if let Some(l) = &self.live {
            let want = target.as_ref().filter(|t| t.0 == l.dev && !l.once).map(|t| (t.1.clone(), t.2));
            let through_live = want.is_some();
            *l.peek.lock().unwrap() = want;
            if through_live {
                return;
            }
        }
        let Some((dev, zone, address)) = target else {
            self.peek = None;
            return;
        };
        if self.peek.as_ref().is_some_and(|p| p.dev == dev && p.zone == zone && p.address == address) {
            return;
        }
        let Some(conn) = self.project.device(dev).map(|d| d.conn.clone()) else { return };
        self.peek = Some(Peek { dev, zone: zone.clone(), address, regs: vec![], error: None });
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let p = match conn.connect() {
                Ok(mut c) => {
                    attach_log(&mut c, dev, &tx, &ctx);
                    read_ahead(&mut c, dev, &zone, address)
                }
                Err(e) => Peek { dev, zone, address, regs: vec![], error: Some(e) },
            };
            let _ = tx.send(Msg::Peek(p));
            ctx.request_repaint();
        });
    }

    /// Everything about one row: its value, its curve, its registers read in every way, its settings.
    fn row_panel(&mut self, ui: &mut egui::Ui) {
        let ctx = &ui.ctx().clone();
        let target = self.raw_dlg.and_then(|(id, row)| {
            let c = self.project.device(id)?.table.get(row)?;
            // out of the live view, opening a connection for the next registers is the user's choice
            let live = self.live.as_ref().is_some_and(|l| l.dev == id && !l.once);
            (!c.is_bit_zone() && (live || self.peek_ask)).then(|| (id, c.zone.clone(), c.address))
        });
        self.sync_peek(ctx, target);
        let Some((dev_id, row)) = self.raw_dlg else { return };
        let Some(chk) = self.project.device(dev_id).and_then(|d| d.table.get(row)).cloned() else {
            self.raw_dlg = None;
            return;
        };
        let mut regs: Vec<u16> = self.rt.get(&dev_id).and_then(|r| r.results.get(row)).map(|r| r.raw.clone()).unwrap_or_default();
        let own = regs.len();
        let peek = self.peek.as_ref().filter(|p| p.dev == dev_id && p.zone == chk.zone && p.address == chk.address);
        let peek_error = peek.and_then(|p| p.error.clone());
        let reading = peek.is_some_and(|p| p.regs.is_empty() && p.error.is_none());
        let ahead = peek.is_some_and(|p| p.regs.len() > own);
        if let Some(p) = peek.filter(|_| ahead) {
            regs = p.regs.clone();
        }
        let lang = self.prefs.lang;
        let mut read_again = false;
        let base = self.project.device(dev_id).map(|d| d.conn.address_base.min(1)).unwrap_or(0);
        let pal = style::pal();
        let mut open = true;
        let mut apply: Option<(DataFormat, ByteOrder)> = None;
        // bit view (integer formats): toggling a bit prepares a write, confirmed afterwards
        let layout = regbee::conv::int_layout(chk.format);
        let logical = regbee::conv::logical_from_regs(&regs, chk.format, chk.order);
        let can_write = chk.zone == "holding" && self.write_on.contains(&dev_id);
        let mut toggled: Option<u32> = None;
        let mut edited = chk.clone();
        let mut enlarge = false;
        let title = |ui: &mut egui::Ui, text: &str| {
            ui.add_space(12.0);
            ui.label(RichText::new(text).family(style::semibold()));
        };

        // ---- name, value, curve
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                open = !aqua::close_button(ui, false).on_hover_text(tr("Fermer le volet", "Close the panel")).clicked();
                ui.scope(|ui| {
                    style::quiet_fields(ui);
                    ui.add(egui::TextEdit::singleline(&mut edited.name).align(egui::Align2::LEFT_CENTER).font(egui::TextStyle::Heading).margin(egui::Margin::symmetric(0, 3)).desired_width(f32::INFINITY));
                });
            });
        });
        let result = self.rt.get(&dev_id).and_then(|r| r.results.get(row));
        match result {
            Some(r) if r.ok => {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.label(RichText::new(r.value.as_deref().unwrap_or("—")).family(style::semibold()).size(26.0));
                    ui.label(RichText::new(&chk.unit).size(15.0).color(grey()));
                });
            }
            Some(r) => style::status_wrapped(ui, "✘", red(), &r.detail),
            None => {
                ui.label(RichText::new(tr("Pas encore lue : lance « Lire une fois » ou « Vue en direct ».", "Not read yet: use “Read once” or “Live view”.")).color(grey()));
            }
        }
        if let Some(q) = self.rt.get(&dev_id).and_then(|r| r.history.get(&history::Key::of(&chk))).filter(|_| history::plottable(&chk)) {
            ui.add_space(4.0);
            enlarge = trend::sparkline(ui, q, lang, 54.0).clicked();
        }

        // ---- the same registers, read in every way
        if !chk.is_bit_zone() {
            title(ui, tr("Lire ces registres autrement", "Read these registers another way"));
            if !regs.is_empty() {
                ui.label(RichText::new(tr("Clique une valeur pour adopter son format. En gris : peu vraisemblable pour une mesure.", "Click a value to adopt its format. Greyed out: unlikely for a measurement.")).small().color(grey()));
                ui.add_space(4.0);
            }
            let cell = |ui: &mut egui::Ui, w: f32, fmt: DataFormat, ord: ByteOrder, apply: &mut Option<(DataFormat, ByteOrder)>| {
                let v = decode(&regs, fmt, ord);
                let used = fmt == chk.format && (ord == chk.order || (fmt.regs() == Some(1) && ord == ByteOrder::Abcd && chk.order == ByteOrder::Cdab));
                let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 24.0), egui::Sense::click());
                let ink = if used { pal.on_accent } else if v.as_ref().is_ok_and(plausible) { pal.ink } else { pal.mute.gamma_multiply(0.75) };
                let look = if used { aqua::Look::vivid(pal.gel_accent) } else if resp.hovered() { aqua::Look { fill: pal.sel, border: pal.accent } } else { aqua::Look { fill: pal.surface, border: pal.line } };
                let p = ui.painter();
                p.extend(aqua::gel_shapes(rect, 3.0, look));
                let txt = v.map(|v| v.to_string()).unwrap_or_else(|_| "—".into());
                // long 64-bit integers: smaller rather than cut
                let size = if txt.len() as f32 * 7.2 > w - 8.0 { 10.0 } else { 12.0 };
                p.with_clip_rect(rect).text(rect.right_center() - egui::vec2(6.0, 0.0), egui::Align2::RIGHT_CENTER, &txt, egui::FontId::monospace(size), ink);
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(format!("{txt}\n{} {}, {}", tr("Utiliser", "Use"), fmt.label(), ord.label())).clicked() {
                    *apply = Some((fmt, ord));
                }
            };
            let grid = |ui: &mut egui::Ui, orders: &[(ByteOrder, &str)], heads: &[(&str, DataFormat)], apply: &mut Option<(DataFormat, ByteOrder)>| {
                ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
                ui.spacing_mut().interact_size.y = 14.0;
                let (lw, n) = (42.0, 3.0);
                let w = ((ui.available_width() - lw - 4.0 * n) / n).floor();
                ui.horizontal(|ui| {
                    ui.add_space(lw + 4.0);
                    for (h, _) in heads {
                        let (r, _) = ui.allocate_exact_size(egui::vec2(w, 14.0), egui::Sense::hover());
                        ui.painter().text(r.right_center() - egui::vec2(6.0, 0.0), egui::Align2::RIGHT_CENTER, h, egui::FontId::proportional(11.0), pal.mute);
                    }
                });
                for (ord, name) in orders {
                    ui.horizontal(|ui| {
                        let (r, resp) = ui.allocate_exact_size(egui::vec2(lw, 24.0), egui::Sense::hover());
                        ui.painter().text(r.left_center(), egui::Align2::LEFT_CENTER, name, egui::FontId::monospace(12.0), pal.mute);
                        resp.on_hover_text(ord.label());
                        for (_, f) in heads {
                            cell(ui, w, *f, *ord, apply);
                        }
                    });
                }
            };
            const ORDERS: [(ByteOrder, &str); 4] = [(ByteOrder::Abcd, "ABCD"), (ByteOrder::Cdab, "CDAB"), (ByteOrder::Badc, "BADC"), (ByteOrder::Dcba, "DCBA")];
            if !regs.is_empty() {
                ui.scope(|ui| grid(ui, &[(ByteOrder::Abcd, "AB"), (ByteOrder::Badc, "BA")], &[("UInt16", DataFormat::U16), ("Int16", DataFormat::I16)], &mut apply));
            }
            if regs.len() >= 2 {
                ui.add_space(4.0);
                ui.scope(|ui| grid(ui, &ORDERS, &[("Float32", DataFormat::F32), ("UInt32", DataFormat::U32), ("Int32", DataFormat::I32)], &mut apply));
            }
            if regs.len() >= 4 {
                ui.add_space(4.0);
                egui::CollapsingHeader::new(tr("Sur 64 bits (4 registres)", "On 64 bits (4 registers)")).id_salt(("raw64", dev_id)).default_open(chk.format.regs() == Some(4)).show_unindented(ui, |ui| {
                    grid(ui, &ORDERS, &[("Float64", DataFormat::F64), ("UInt64", DataFormat::U64), ("Int64", DataFormat::I64)], &mut apply);
                });
            }
            if !regs.is_empty() {
                egui::CollapsingHeader::new(tr("Registres bruts", "Raw registers")).id_salt(("raw_regs", dev_id)).show_unindented(ui, |ui| {
                    egui::Grid::new(("raw_grid", dev_id)).num_columns(4).spacing([14.0, 3.0]).show(ui, |ui| {
                        for (k, w) in regs.iter().enumerate() {
                            ui.label(RichText::new(format!("{}", chk.address as usize + base as usize + k)).monospace().color(grey()));
                            ui.label(RichText::new(format!("{w:04X}")).monospace());
                            ui.label(RichText::new(format!("{w}")).monospace());
                            ui.label(RichText::new(format!("{:04b} {:04b} {:04b} {:04b}", w >> 12, (w >> 8) & 15, (w >> 4) & 15, w & 15)).monospace().color(grey()));
                            ui.end_row();
                        }
                    });
                    let ascii: String = regs.iter().flat_map(|w| w.to_be_bytes()).map(|b| if (0x20..0x7F).contains(&b) { b as char } else { '·' }).collect();
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("ASCII").small().color(grey()));
                        ui.label(RichText::new(ascii).monospace());
                    });
                });
            }
            ui.horizontal_wrapped(|ui| {
                if reading {
                    ui.spinner();
                    ui.label(RichText::new(tr("Lecture en cours…", "Reading…")).small().color(grey()));
                } else {
                    if let Some(e) = &peek_error {
                        ui.label(RichText::new(format!("{} {e}", tr("Registres suivants illisibles :", "Cannot read the next registers:"))).small().color(red()));
                    }
                    let label = if ahead { tr("↻ Relire", "↻ Read again") } else { tr("Lire aussi les registres suivants", "Also read the next registers") };
                    read_again = regs.len() < 4 && !ahead && ui.gel_small(label).on_hover_text(tr("Lit jusqu'à 4 registres à partir de cette adresse, pour voir les valeurs sur 32 et 64 bits", "Reads up to 4 registers from this address, to show the 32- and 64-bit values")).clicked();
                    if ahead {
                        ui.label(RichText::new(format!("{} {own} {}", tr("La ligne lit", "The row reads"), tr("registre(s) ; les suivants sont lus en plus, tant que ce volet est ouvert.", "register(s); the next ones are read too, while this panel is open."))).small().color(grey()));
                    }
                }
            });
            // ---- bits
            if let (Some((nb, _)), Some(l)) = (layout, logical) {
                title(ui, tr("Bits de la valeur", "Bits of the value"));
                toggled = bits::number_grid(ui, ("raw_bits", dev_id), l, nb, can_write, &|_| None);
                let note = if chk.zone != "holding" {
                    tr("Lecture seule : seule la zone Holding (FC03) peut s'écrire.", "Read-only: only the Holding zone (FC03) can be written.")
                } else if !can_write {
                    tr("Pour basculer un bit, active d'abord l'écriture (en haut de l'appareil).", "To toggle a bit, enable writing first (at the top of the device).")
                } else {
                    tr("Un clic sur un bit prépare l'écriture : tu la confirmes ensuite.", "Clicking a bit prepares the write: you confirm it next.")
                };
                ui.label(RichText::new(note).small().color(if can_write { orange() } else { grey() }));
            }
        }

        // ---- settings of the row
        title(ui, tr("Réglages de la ligne", "Row settings"));
        ui.add_space(2.0);
        let groups = self.project.device(dev_id).map(|d| d.groups.clone()).unwrap_or_default();
        table::row_form(ui, &mut edited, &groups, dev_id, row, self.prefs.addr_mode, base, lang);
        ui.add_space(12.0);
        if ui.gel(tr("Supprimer la ligne", "Delete the row")).clicked() {
            self.del_row = Some((dev_id, row));
        }
        ui.add_space(8.0);
        if edited != chk {
            if let Some(c) = self.project.device_mut(dev_id).and_then(|d| d.table.get_mut(row)) {
                *c = edited;
            }
            self.mark_dirty();
            self.sync_live();
        }
        if enlarge {
            self.trend_dlg = Some((dev_id, history::Key::of(&chk)));
        }
        if read_again {
            self.peek = None;
            self.peek_ask = true;
        }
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
            self.status = format!("{} {}{} {}, {}", tr("Ligne", "Row"), quoted(&chk.name), colon(), f.label(), o.label());
            // a wider format covers the next addresses: say which rows now read inside it
            let end = chk.address as u32 + f.regs().unwrap_or(1) as u32;
            let inside: Vec<String> = self.project.device(dev_id).map(|d| d.table.iter().filter(|c| c.zone == chk.zone && c.address > chk.address && (c.address as u32) < end).map(|c| quoted(&c.name)).collect()).unwrap_or_default();
            if !inside.is_empty() {
                self.status += &format!(" · {} {}", tr("à supprimer sans doute, déjà compris dans cette valeur :", "probably to delete, already part of this value:"), inside.join(", "));
            }
        }
        if let (Some(i), Some(l)) = (toggled, logical) {
            let one = Check { bits: true, bit: Some(i as u8), ..chk.clone() };
            let text = (((l >> i) & 1) ^ 1).to_string();
            self.write_dlg = Some(WriteDlg { dev: dev_id, check: Some(one), text, gate: String::new(), verify: true, reversible: false, steps: None, busy: false, quick: false });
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
        let mut cancel = false;
        let title = if dlg.check.is_some() { t("Écrire une valeur", "Write a value") } else { t("Activer l'écriture", "Enable writing") };
        let current = dlg.check.as_ref().and_then(|c| {
            let i = dev.table.iter().position(|x| x.zone == c.zone && x.address == c.address && x.single_bit() == c.single_bit())?;
            let r = self.rt.get(&dev.id)?.results.get(i)?;
            if r.ok { r.value.clone() } else { None }
        });
        // a single-bit write needs the registers: from the table, or from the readings window
        let regs = dlg.check.as_ref().and_then(|c| {
            let read = dev.table.iter().enumerate().find(|(_, x)| x.zone == c.zone && x.address == c.address && x.format == c.format);
            read.and_then(|(i, _)| self.rt.get(&dev.id)?.results.get(i)).map(|r| r.raw.clone()).filter(|r| !r.is_empty())
        });
        let plan = dlg.check.as_ref().map(|c| wr::plan_with(c, &dlg.text, regs.as_deref().unwrap_or(&[])));
        OsWindow::new(title).id_salt("write").open(&mut open).resizable(false).show(ctx, |ui| {
            if let Some(c) = &dlg.check {
                ui.label(RichText::new(format!("{} · {} {}", c.name, table::zone_label(&c.zone), c.address as u32 + dev.conn.address_base.min(1) as u32)).strong());
                if !dlg.quick {
                    ui.label(format!("{} {}  ·  {} {}", t("Appareil :", "Device:"), dev.name, t("valeur actuelle :", "current value:"), current.clone().unwrap_or_else(|| "—".into())));
                }
                ui.add_space(6.0);
            }
            if !on {
                ui.label(RichText::new(format!("{} {}. {}", t("⚠ L'écriture est désactivée pour", "⚠ Writing is disabled for"), quoted(&dev.name), t("Écrire peut modifier le fonctionnement de l'équipement, voire arrêter un procédé : ne jamais utiliser sur un équipement en production.", "Writing can change how the equipment works, even stop a process: never use on production equipment."))).color(red));
                ui.add_space(4.0);
                ui.label(format!("{} {WRITE_WORD}. {}", t("Pour l'activer, tape le mot", "To enable it, type the word"), t("Ensuite un clic sur une valeur (soulignée en rouge) suffit pour l'écrire sur cet appareil, avec confirmation, jusqu'à ce que tu désactives l'écriture (elle est aussi coupée à la fermeture du projet).", "After that, a click on a value (underlined in red) is enough to write it to this device, with confirmation, until you disable writing (it is also switched off when the project closes).")));
                let gr = ui.add(egui::TextEdit::singleline(&mut dlg.gate).align(egui::Align2::LEFT_CENTER).hint_text(WRITE_WORD).desired_width(200.0));
                if dlg.gate.is_empty() {
                    gr.request_focus();
                }
                let ok = dlg.gate.trim().eq_ignore_ascii_case(WRITE_WORD);
                let mut b = Gel::new(RichText::new(t("Activer l'écriture pour cet appareil", "Enable writing for this device")).color(if ok { Color32::WHITE } else { grey() }));
                if ok {
                    b = b.fill(red);
                }
                enable = ui.add_enabled(ok, b).clicked();
                return;
            }
            let Some(c) = dlg.check.clone() else { return };
            if dlg.quick && dlg.steps.is_none() {
                ui.label(RichText::new(format!("{} {} {} {} ?", t("Passer", "Set"), quoted(&c.name), t("à", "to"), dlg.text)).size(15.0).strong());
                match plan.as_ref() {
                    // a single bit of a register is planned again from a fresh read when writing
                    Some(Ok(p)) => {
                        ui.label(RichText::new(format!("{} · {}", p.fc_name(), dev.name)).small().color(grey()));
                    }
                    Some(Err(e)) => {
                        ui.label(RichText::new(e).color(red));
                    }
                    None => {}
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let ready = matches!(plan, Some(Ok(_))) && !dlg.busy;
                    if ui.add_enabled(ready, Gel::new(RichText::new(t("Oui, écrire", "Yes, write")).color(Color32::WHITE)).fill(red)).clicked() {
                        do_write = true;
                    }
                    if ui.gel(t("Annuler", "Cancel")).clicked() {
                        cancel = true;
                    }
                });
                if dlg.busy {
                    ui.label(RichText::new(t("Écriture en cours…", "Writing…")).color(grey()));
                }
            } else if dlg.steps.is_none() {
                ui.horizontal(|ui| {
                    ui.label(t("Valeur à écrire :", "Value to write:"));
                    let r = ui.add(egui::TextEdit::singleline(&mut dlg.text).align(egui::Align2::LEFT_CENTER).desired_width(140.0));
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
                        if dev.conn.is_broadcast() {
                            ui.label(RichText::new(t("⚠ Esclave 0 = diffusion (broadcast) : aucune réponse ne reviendra.", "⚠ Slave 0 = broadcast: no answer will come back.")).color(orange()));
                        }
                    }
                    Some(Err(e)) if !dlg.text.trim().is_empty() => {
                        ui.label(RichText::new(e).color(red));
                    }
                    _ => {}
                }
                ui.add_space(4.0);
                if dev.conn.is_broadcast() {
                    (dlg.verify, dlg.reversible) = (false, false);
                }
                ui.add_enabled_ui(!dev.conn.is_broadcast(), |ui| {
                    ui.gel_check(&mut dlg.verify, t("Relire pour vérifier", "Read back to check"));
                    ui.gel_check(&mut dlg.reversible, t("Test réversible (écrit, vérifie, puis remet l'ancienne valeur)", "Reversible test (writes, checks, then restores the old value)"));
                });
                ui.add_space(6.0);
                let ready = matches!(plan, Some(Ok(_))) && !dlg.busy;
                let label = format!("{} {} {} {}", t("Écrire", "Write"), if dlg.text.trim().is_empty() { "…" } else { dlg.text.trim() }, t("dans", "in"), quoted(&c.name));
                let mut b = Gel::new(RichText::new(label).color(if ready { Color32::WHITE } else { grey() }));
                if ready {
                    b = b.fill(red);
                }
                if ui.add_enabled(ready, b).on_hover_text(format!("{} {} {} {}", t("Je confirme : écrire", "I confirm: write"), dlg.text.trim(), t("sur", "on"), quoted(&dev.name))).clicked() {
                    do_write = true;
                }
                if dlg.busy {
                    ui.label(RichText::new(t("Écriture en cours…", "Writing…")).color(grey()));
                }
            } else if let Some(steps) = &dlg.steps {
                for s in steps {
                    style::status_wrapped(ui, if s.ok { "✔" } else { "✘" }, if s.ok { green() } else { red }, s.text.clone());
                }
                ui.add_space(6.0);
                if ui.gel(t("Écrire une autre valeur", "Write another value")).clicked() {
                    dlg.steps = None;
                    dlg.text.clear();
                }
            }
        });
        if enable {
            self.write_on.insert(dev.id);
            self.status = format!("{} {}{} {}", tr("Écriture ACTIVÉE pour", "Writing ENABLED for"), quoted(&dev.name), colon(), tr("confirmation demandée à chaque écriture", "every write asks for confirmation"));
            // unlock only: close; from a row: go on to entering the value
            if dlg.check.is_none() {
                open = false;
            }
        }
        if do_write {
            if let (Some(c), Some(Ok(p))) = (dlg.check.clone(), plan) {
                dlg.busy = true;
                if dev.conn.link == Link::Serial {
                    self.stop_live(); // a serial port can only be opened once
                }
                let (conn, id, verify, reversible) = (dev.conn.clone(), dev.id, dlg.verify, dlg.reversible);
                let (tx, ctx2) = (self.tx.clone(), ctx.clone());
                std::thread::spawn(move || {
                    let steps = match conn.connect() {
                        Ok(mut cl) => {
                            attach_log(&mut cl, id, &tx, &ctx2);
                            wr::execute(&mut cl, &c, &p, verify, reversible)
                        }
                        Err(e) => vec![wr::Step { text: format!("{} {e}", tr("Connexion impossible :", "Connection failed:")), ok: false }],
                    };
                    let _ = tx.send(Msg::Written(id, steps));
                    ctx2.request_repaint();
                });
            }
        }
        if open && !cancel {
            self.write_dlg = Some(dlg);
        }
    }

    fn report_window(&mut self, ctx: &egui::Context) {
        let Some((id, mut fmt)) = self.report_dlg else { return };
        let lang = self.prefs.lang;
        let t = |fr: &'static str, en: &'static str| lang.pick(fr, en);
        let (mut open, mut save) = (true, false);
        OsWindow::new(t("Exporter un rapport", "Export a report")).open(&mut open).resizable(false).show(ctx, |ui| {
            ui.label(t("Format du fichier :", "File format:"));
            ui.gel_radio(&mut fmt, 0, t("CSV (Excel, point-virgule)", "CSV (Excel, semicolon)"));
            ui.gel_radio(&mut fmt, 1, t("JSON (traitement automatique)", "JSON (for scripts)"));
            ui.gel_radio(&mut fmt, 2, t("Texte lisible", "Readable text"));
            ui.add_space(6.0);
            save = ui.gel(t("Enregistrer…", "Save…")).clicked();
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
            ui.gel_check(&mut self.journal_errors_only, t("Erreurs seulement", "Errors only"));
            if ui.gel(t("Vider", "Clear")).clicked() {
                self.journal.clear();
            }
            if ui.gel(t("Copier", "Copy")).clicked() {
                let txt = self.journal_text();
                ui.ctx().copy_text(txt);
            }
            if ui.gel(t("Enregistrer…", "Save…")).clicked() {
                if let Some(path) = rfd::FileDialog::new().add_filter(tr("Texte", "Text"), &["txt", "log"]).set_file_name("regbee-journal.txt").save_file() {
                    let header = format!("{}\n{} {}\n\n", tr("Regbee — journal des échanges (heures UTC, trames = unité + PDU Modbus)", "Regbee — exchange log (UTC times, frames = unit + Modbus PDU)"), tr("Exporté le", "Exported on"), report::utc_string(std::time::SystemTime::now()));
                    self.status = match std::fs::write(&path, header + &self.journal_text() + "\n") {
                        Ok(()) => format!("{} {}", tr("Journal enregistré :", "Log saved:"), path.display()),
                        Err(e) => format!("{} {e}", tr("Enregistrement impossible :", "Cannot save:")),
                    };
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.gel_small("×").clicked() {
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
            Ok(()) => format!("{} {}", tr("Table exportée :", "Table exported:"), path.display()),
            Err(e) => format!("{} {e}", tr("Export impossible :", "Export failed:")),
        };
    }

    // ------------------------------------------------------------ user interface
    fn menu_ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let lang = self.prefs.lang;
        let t = |fr: &'static str, en: &'static str| lang.pick(fr, en);
        let item = |ui: &mut egui::Ui, label: &str, sc: Option<&KeyboardShortcut>, enabled: bool| -> bool {
            let mut b = Gel::new(label);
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
                if ui.add(Gel::new(t("Quitter", "Quit")).shortcut_text(quit_text)).clicked() {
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
                if ui.add(Gel::new(format!("{}{}", if side { "✓ " } else { "   " }, t("Liste des appareils", "Device list"))).shortcut_text(shortcut_text(&ctx, &SC_SIDE))).clicked() {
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
                        if ui.choice_label(self.prefs.addr_mode == m, t(fr, en)).clicked() {
                            self.prefs.addr_mode = m;
                            self.prefs.save();
                            ui.close();
                        }
                    }
                });
                ui.menu_button(t("Mode du tableau", "Table mode"), |ui| {
                    for (m, fr, en) in [(UiMode::Simple, "Simplifié", "Simple"), (UiMode::Expert, "Expert", "Expert"), (UiMode::Custom, "Personnalisé", "Custom")] {
                        if ui.choice_label(self.prefs.ui_mode == m, t(fr, en)).clicked() {
                            self.prefs.ui_mode = m;
                            self.prefs.save();
                            ui.close();
                        }
                    }
                });
                if ui.choice_label(self.prefs.hide_empty, t("Masquer les colonnes vides", "Hide empty columns")).clicked() {
                    self.prefs.hide_empty = !self.prefs.hide_empty;
                    self.prefs.save();
                    ui.close();
                }
                if ui.gel(t("Réinitialiser la largeur des colonnes", "Reset column widths")).clicked() {
                    self.width_gen += 1;
                    ui.close();
                }
                ui.separator();
                let theme = self.prefs.theme;
                for (th, fr, en) in [(Theme::System, "Apparence : comme le système", "Appearance: same as the system"), (Theme::Light, "Apparence : claire", "Appearance: light"), (Theme::Dark, "Apparence : sombre", "Appearance: dark")] {
                    if ui.choice_label(theme == th, t(fr, en)).clicked() {
                        self.set_prefs(&ctx, lang, th);
                        ui.close();
                    }
                }
                ui.separator();
                for (l, name) in [(Lang::Fr, "Français"), (Lang::En, "English")] {
                    if ui.choice_label(lang == l, name).clicked() {
                        self.set_prefs(&ctx, l, theme);
                        ui.close();
                    }
                }
                ui.separator();
                if ui.choice_label(self.prefs.preview, t("Aperçu de la feuille de route (exemples)", "Roadmap preview (examples)")).clicked() {
                    self.prefs.preview = !self.prefs.preview;
                    self.prefs.save();
                    self.page = Default::default();
                    ui.close();
                }
            });
            ui.menu_button(t("Appareil", "Device"), |ui| {
                if item(ui, t("Lire une fois", "Read once"), Some(&SC_READ), has_dev) {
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
                if ui.add(Gel::new(label).shortcut_text(shortcut_text(&ctx, &SC_JOURNAL))).clicked() {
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
                if item(ui, t("Décodeur de trame hexa", "Hex frame decoder"), None, true) {
                    self.hex_open = true;
                }
                if item(ui, t("Profils d'équipements", "Device profiles"), None, true) {
                    self.profiles.open();
                }
            });
            ui.menu_button(t("Aide", "Help"), |ui| {
                let help_text = shortcut_text(&ctx, &SC_HELP);
                if ui.add(Gel::new(t("Documentation", "Documentation")).shortcut_text(help_text)).clicked() {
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

    /// Help windows (shortcuts, documentation, about).
    fn help_windows(&mut self, ctx: &egui::Context) {
        let lang = self.prefs.lang;
        let t = |fr: &'static str, en: &'static str| lang.pick(fr, en);
        if self.keys_open {
            let mut open = true;
            OsWindow::new(t("Raccourcis clavier", "Keyboard shortcuts")).open(&mut open).resizable(false).show(ctx, |ui| {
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
            OsWindow::new(t("Documentation", "Documentation")).id_salt("help").open(&mut open).default_size([780.0, 540.0]).scroll(false).show(ctx, |ui| {
                help::show(ui, lang, &mut self.help, &keys);
            });
            self.help_open = open;
        }
        self.report_window(ctx);
        self.compare_window(ctx);
        self.write_window(ctx);
        if self.about_open {
            let mut open = true;
            OsWindow::new(t("À propos de Regbee", "About Regbee")).open(&mut open).resizable(false).show(ctx, |ui| {
                ui.horizontal(|ui| {
                    style::logo(ui, 64.0);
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
        ui.horizontal(|ui| {
            ui.heading(tr("Appareils", "Devices"));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add_enabled(!self.project.devices.is_empty(), Gel::new("↻").small()).on_hover_text(tr("Vérifier tous : teste si chaque appareil répond", "Check all: tests whether each device answers")).clicked() {
                    self.ping_all(ctx);
                }
            });
        });
        ui.horizontal(|ui| {
            let w = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
            if ui.add(Gel::new(tr("+ Ajouter", "+ Add")).min_size(egui::vec2(w, 0.0))).clicked() {
                self.add_open = true;
            }
            if ui.add(Gel::new(tr("Scanner", "Scan")).min_size(egui::vec2(w, 0.0))).on_hover_text(tr("Cherche des appareils sur le réseau ou le port série", "Looks for devices on the network or the serial port")).clicked() {
                self.scan_open = true;
            }
        });
        ui.add_space(6.0);
        let tools_h = 3.0 * (ui.spacing().interact_size.y + 2.0) + 14.0;
        let list_h = (ui.available_height() - tools_h).max(60.0);
        let mut pick = None;
        let mut del_dev = None;
        egui::ScrollArea::vertical().max_height(list_h).auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let pal = style::pal();
            for d in &self.project.devices {
                let st = self.status_of(d.id);
                let sel = self.selected == Some(d.id) && self.page == preview::Page::Device;
                let slot = ui.painter().add(egui::Shape::Noop);
                let mut on_x = false;
                let inner = egui::Frame::new().inner_margin(egui::Margin::symmetric(8, 6)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 1.0;
                    let hot = ui.rect_contains_pointer(ui.max_rect().expand(8.0));
                    let line = egui::vec2(ui.available_width(), 20.0);
                    ui.allocate_ui_with_layout(line, egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        aqua::dot(ui, st.color(), 10.0).on_hover_text(st.label());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if sel || hot {
                                let x = aqua::close_button(ui, true).on_hover_text(tr("Supprimer l'appareil", "Delete the device"));
                                on_x = x.hovered();
                                if x.clicked() {
                                    del_dev = Some(d.id);
                                }
                            }
                            if self.live.as_ref().is_some_and(|l| l.dev == d.id && !l.once) {
                                ui.label(RichText::new(tr("en direct", "live")).small().color(green()));
                            }
                            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                ui.add(egui::Label::new(RichText::new(&d.name).family(style::semibold())).selectable(false).truncate());
                            });
                        });
                    });
                    // serial: adapter name (e.g. "FTDI USB-RS485 (USB)") rather than /dev/cu.usbserial-…
                    let usb = (d.conn.link == Link::Serial).then(|| self.port_labels.get(&d.conn.serial)).flatten();
                    let link = usb.map(|n| d.conn.label().replacen(&d.conn.serial, n, 1)).unwrap_or_else(|| d.conn.label());
                    ui.horizontal(|ui| {
                        ui.spacing_mut().interact_size.y = 14.0;
                        ui.add_space(20.0);
                        let (text, color) = if st == Status::Offline { (format!("{} · {link}", st.label()), red()) } else { (link, grey()) };
                        ui.add(egui::Label::new(RichText::new(text).small().color(color)).selectable(false).truncate());
                    });
                });
                let rect = inner.response.rect;
                let r = ui.interact(rect, ui.scope_id().with(("dev", d.id)), egui::Sense::hover());
                let over = r.contains_pointer() && !on_x;
                if sel || over {
                    let fill = if sel { pal.head.lerp_to_gamma(pal.gel_accent, if pal.dark { 0.34 } else { 0.16 }) } else { pal.head.lerp_to_gamma(pal.ink, 0.06) };
                    let mut v = vec![egui::Shape::rect_filled(rect, pal.r, fill)];
                    if sel && pal.os == style::Os::Windows {
                        // Windows marks the current item with a short bar
                        v.push(egui::Shape::rect_filled(egui::Rect::from_center_size(rect.left_center() + egui::vec2(1.5, 0.0), egui::vec2(3.0, 18.0)), 1.5, pal.gel_accent));
                    }
                    ui.painter().set(slot, egui::Shape::Vec(v));
                }
                if over {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    if ui.input(|i| i.pointer.primary_clicked()) {
                        pick = Some(d.id);
                    }
                }
            }
        });
        ui.separator();
        ui.spacing_mut().item_spacing.y = 2.0;
        let lang = self.prefs.lang;
        let entry = |ui: &mut egui::Ui, on: bool, text: &str, right: &str| {
            let r = ui.scope(|ui| {
                ui.set_width(ui.available_width());
                let b = egui::Button::selectable(on, text).right_text(RichText::new(right).small().color(grey())).min_size(egui::vec2(ui.available_width(), 0.0));
                ui.add(b)
            });
            r.inner.clicked()
        };
        if self.prefs.preview {
            for (p, version) in [(preview::Page::Library, "0.4"), (preview::Page::Diagnostic, "0.5"), (preview::Page::Simulator, "0.6")] {
                if entry(ui, self.page == p, p.short(lang), &format!("{} {version}", tr("aperçu", "preview"))) {
                    self.page = p;
                }
            }
        } else {
            if entry(ui, false, tr("Profils d'équipements", "Device profiles"), "") {
                self.profiles.open();
            }
            if entry(ui, false, tr("Décodeur de trame", "Frame decoder"), "") {
                self.hex_open = true;
            }
            if entry(ui, self.journal_open, tr("Journal des échanges", "Exchange log"), &shortcut_text(ctx, &SC_JOURNAL)) {
                self.journal_open = !self.journal_open;
            }
        }
        if let Some(id) = del_dev {
            self.confirm = Some(Confirm::DeleteDevice(id));
        }
        if let Some(id) = pick {
            self.page = preview::Page::Device;
            if self.selected != Some(id) {
                self.selected = Some(id);
                self.raw_dlg = None;
            }
        }
    }

    /// First screen, without any device: the two ways to start, and how to practise.
    fn welcome_ui(&mut self, ui: &mut egui::Ui) {
        ui.add_space((ui.available_height() * 0.18).max(20.0));
        ui.vertical_centered(|ui| {
            ui.set_max_width(460.0);
            style::logo(ui, 72.0);
            ui.add_space(8.0);
            ui.label(RichText::new(tr("Quel appareil veux-tu explorer ?", "Which device do you want to explore?")).family(style::semibold()).size(22.0));
            ui.add_space(10.0);
            let size = egui::vec2(400.0, 38.0);
            if ui.add(Gel::new(tr("Je connais son adresse", "I know its address")).primary().min_size(size)).clicked() {
                self.add_open = true;
            }
            if ui.add(Gel::new(tr("Le chercher sur le réseau ou le port série", "Look for it on the network or the serial port")).min_size(size)).clicked() {
                self.scan_open = true;
            }
            if ui.add(Gel::new(tr("Ouvrir un projet enregistré…", "Open a saved project…")).min_size(size)).clicked() {
                self.open_project();
            }
            ui.add_space(10.0);
            ui.label(RichText::new(tr("Sans matériel : lance « regbee sim » dans un terminal, puis ajoute 127.0.0.1, port 5020.", "Without hardware: run “regbee sim” in a terminal, then add 127.0.0.1, port 5020.")).small().color(grey()));
        });
    }

    /// Side panel of the selected device: its row, or its link.
    fn side_ui(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| match self.side {
            Some(Side::Link) => self.link_panel(ui),
            _ => self.row_panel(ui),
        });
    }

    fn link_panel(&mut self, ui: &mut egui::Ui) {
        let Some(mut dev) = self.selected.and_then(|id| self.project.device(id)).cloned() else { return };
        let id = dev.id;
        ui.horizontal(|ui| {
            ui.heading(tr("Liaison", "Link"));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if aqua::close_button(ui, false).on_hover_text(tr("Fermer le volet", "Close the panel")).clicked() {
                    self.side = None;
                }
            });
        });
        let (summary, color) = self.link_summary();
        ui.label(RichText::new(summary).color(color));
        if let Some(idn) = &dev.identity {
            ui.label(RichText::new(format!("{} {idn}", tr("Identification :", "Identification:"))).color(grey()));
        }
        ui.add_space(8.0);
        let before = dev.conn.clone();
        let mut edit = self.edit_conn;
        let reset = self.config_panel(ui, &mut dev.conn, id, &mut edit);
        self.edit_conn = edit;
        if reset {
            if let Some(rt) = self.rt.get_mut(&id) {
                rt.diag = Diag::default();
            }
        }
        if dev.conn != before {
            // another connection may reach another device: its curves start again
            if let Some(rt) = self.rt.get_mut(&id) {
                rt.history.clear();
            }
            if let Some(d) = self.project.device_mut(id) {
                d.conn = dev.conn;
            }
            self.mark_dirty();
        }
    }

    fn device_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let Some(id) = self.selected else {
            self.welcome_ui(ui);
            return;
        };
        let Some(orig) = self.project.device(id).cloned() else {
            self.selected = self.project.devices.first().map(|d| d.id);
            return;
        };
        let mut dev = orig.clone();
        let st = self.status_of(id);
        let live_here = self.live.as_ref().map(|l| l.dev == id && !l.once).unwrap_or(false);

        if self.write_on.contains(&id) {
            let mut off = false;
            let lang = self.prefs.lang;
            egui::Frame::new().fill(Color32::from_rgb(170, 30, 30)).inner_margin(egui::Margin::symmetric(10, 4)).corner_radius(style::pal().r).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("{} {} {}", lang.pick("⚠ Écriture active sur", "⚠ Writing enabled for"), quoted(&dev.name), lang.pick(": jamais sur un équipement en production.", ": never on production equipment."))).color(Color32::WHITE).strong());
                    if ui.gel(lang.pick("Désactiver", "Disable")).clicked() {
                        off = true;
                    }
                });
            });
            ui.add_space(4.0);
            if off {
                self.write_on.remove(&id);
                self.status = format!("{} {}", tr("Écriture désactivée pour", "Writing disabled for"), quoted(&dev.name));
            }
        }

        // Title: the device on the left, what can be done with it on the right
        let w_on = self.write_on.contains(&id);
        ui.horizontal(|ui| {
            aqua::dot(ui, st.color(), 15.0).on_hover_text(st.label());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let label = if w_on { self.t("Écriture active", "Writing on") } else { self.t("Lecture seule", "Read-only") };
                let mut b = Gel::new(label);
                if w_on {
                    b = b.stop();
                }
                let tip = if w_on { self.t("Cliquer pour revenir en lecture seule", "Click to go back to read-only") } else { self.t("Cliquer pour activer l'écriture sur cet appareil", "Click to enable writing on this device") };
                if ui.add(b).on_hover_text(tip).clicked() {
                    if w_on {
                        self.write_on.remove(&id);
                        self.status = format!("{} {}", tr("Écriture désactivée pour", "Writing disabled for"), quoted(&dev.name));
                    } else {
                        self.write_dlg = Some(WriteDlg { dev: id, check: None, text: String::new(), gate: String::new(), verify: true, reversible: false, steps: None, busy: false, quick: false });
                    }
                }
                ui.separator();
                if ui.add(egui::DragValue::new(&mut self.interval_s).range(0.2..=60.0).speed(0.1).suffix(" s")).on_hover_text(tr("Vue en direct : une lecture toutes les…", "Live view: one reading every…")).changed() {
                    if let Some(l) = &self.live {
                        l.interval_ms.store((self.interval_s * 1000.0) as u64, Ordering::Relaxed);
                    }
                }
                if live_here {
                    if ui.gel(tr("■ Arrêter", "■ Stop")).on_hover_text(tr("Arrêter la vue en direct", "Stop the live view")).clicked() {
                        self.stop_live();
                    }
                } else if ui.add(Gel::new(tr("▶ Vue en direct", "▶ Live view")).primary()).clicked() {
                    self.start_live(ctx, id, false);
                }
                if ui.add_enabled(!live_here, Gel::new(tr("Lire une fois", "Read once"))).clicked() {
                    self.start_live(ctx, id, true);
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    style::quiet_fields(ui);
                    ui.add(egui::TextEdit::singleline(&mut dev.name).align(egui::Align2::LEFT_CENTER).font(egui::TextStyle::Heading).margin(egui::Margin::symmetric(2, 2)).desired_width(f32::INFINITY));
                });
            });
        });
        // Link in one line; a click opens the details beside the table
        {
            let pal = style::pal();
            let checks = dev.conn.check(&self.serial_ports);
            let (bad, warn) = (checks.iter().filter(|c| c.level == Level::Bad).count(), checks.iter().filter(|c| c.level == Level::Warn).count());
            let on = self.side == Some(Side::Link);
            let slot = ui.painter().add(egui::Shape::Noop);
            let line = ui.horizontal(|ui| {
                ui.spacing_mut().interact_size.y = 20.0;
                ui.add_space(6.0);
                let quiet = |ui: &mut egui::Ui, t: String, c: Color32| {
                    ui.add(egui::Label::new(RichText::new(t).color(c)).selectable(false).truncate());
                };
                if bad > 0 {
                    style::status_icon(ui, "✘", red());
                    quiet(ui, format!("{bad} {}", tr("réglage(s) à corriger", "setting(s) to fix")), red());
                } else if warn > 0 {
                    style::status_icon(ui, "!", orange());
                    quiet(ui, format!("{warn} {}", tr("réglage(s) à vérifier", "setting(s) to check")), orange());
                }
                let rt = self.rt.get(&id);
                if let Some(d) = rt.map(|r| &r.diag).filter(|d| !d.win.is_empty()) {
                    quality_cells(ui, d, 8.0);
                    if d.n_avg > 0 {
                        quiet(ui, fmt_ms(d.last_avg_ms), grey());
                    }
                    if d.unstable() {
                        quiet(ui, format!("{} {} {} {}", tr("liaison instable :", "unstable link:"), d.fails(), tr("échecs sur", "failures out of"), d.win.len()), red());
                    }
                }
                match rt.and_then(|r| r.error.clone()) {
                    Some(e) => quiet(ui, e, red()),
                    None if st == Status::Online => quiet(ui, dev.conn.label(), grey()),
                    None => {
                        let (t, c) = self.link_summary();
                        quiet(ui, t, c);
                    }
                }
                ui.label(RichText::new(if on { "▾" } else { "▸" }).color(pal.accent));
            });
            let rect = line.response.rect;
            let r = ui.interact(rect, ui.scope_id().with("link_line"), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tr("Réglages et état de la liaison", "Link settings and status"));
            if r.hovered() || on {
                ui.painter().set(slot, egui::Shape::rect_filled(rect, pal.r, pal.widget_bg));
            }
            if r.clicked() {
                self.side = if on { None } else { Some(Side::Link) };
            }
        }
        ui.add_space(4.0);
        // a copy: the menus below need the rest of the app
        let res = self.rt.get(&id).map(|r| r.results.clone()).unwrap_or_default();
        let res = res.as_slice();

        // Selection of rows
        self.sel.follow(id, dev.table.len());
        let mut delete: Option<std::collections::BTreeSet<usize>> = None;
        if let Some((_, row)) = self.del_row.take().filter(|(d, _)| *d == id) {
            delete = Some([row].into());
        }
        let mut undo = false;
        let can_undo = self.undo.last().is_some_and(|r| r.dev == id);
        // keys act on the rows only when no field is being typed in
        if !ui.ctx().egui_wants_keyboard_input() && self.confirm.is_none() {
            use egui::{Key, Modifiers};
            let (del, all, none, z) = ui.ctx().input_mut(|i| {
                let del = !self.sel.rows.is_empty() && (i.consume_key(Modifiers::NONE, Key::Delete) | i.consume_key(Modifiers::NONE, Key::Backspace) | i.consume_key(Modifiers::COMMAND, Key::Backspace));
                (del, i.consume_key(Modifiers::COMMAND, Key::A), i.consume_key(Modifiers::NONE, Key::Escape), can_undo && i.consume_key(Modifiers::COMMAND, Key::Z))
            });
            if del {
                delete = Some(self.sel.rows.clone());
            }
            if all {
                self.sel.set(0..dev.table.len());
            }
            if none {
                self.sel.clear();
            }
            undo |= z;
        }
        let picked = self.sel.rows.len();
        let mut adding = false;
        let (cols, hidden) = table::resolve_cols(self.prefs.ui_mode, &self.prefs.custom_cols, self.prefs.hide_empty, &dev, res);
        // One bar: the tools of the table, or those of the selected rows
        ui.horizontal(|ui| {
            if picked < 2 {
                self.add_menu(ui, &mut dev, &mut adding);
                self.columns_menu(ui, &hidden);
                ui.gel_popover(self.t("Groupes", "Groups"), |ui| {
                    if !dev.groups.is_empty() {
                        ui.gel_check(&mut self.grouped, tr("Ranger les lignes par groupe", "Arrange the rows by group"));
                        if self.grouped {
                            ui.horizontal(|ui| {
                                if ui.gel_small(tr("Tout plier", "Fold all")).clicked() {
                                    self.folded.extend(dev.groups.iter().map(|g| (id, g.name.clone())).chain([(id, String::new())]));
                                }
                                if ui.gel_small(tr("Tout déplier", "Unfold all")).clicked() {
                                    self.folded.retain(|(d, _)| *d != id);
                                }
                            });
                        }
                        ui.separator();
                    }
                    table::groups_editor(ui, &mut dev, self.prefs.lang);
                });
                ui.gel_popover(tr("Sélectionner", "Select"), |ui| {
                    let n = dev.table.len();
                    ui.horizontal(|ui| {
                        if ui.gel(tr("Tout", "All")).clicked() {
                            self.sel.set(0..n);
                        }
                        if ui.gel(tr("Rien", "None")).clicked() {
                            self.sel.clear();
                        }
                        if ui.gel(tr("Inverser", "Invert")).clicked() {
                            let rows: Vec<usize> = (0..n).filter(|i| !self.sel.rows.contains(i)).collect();
                            self.sel.set(rows);
                        }
                    });
                    ui.horizontal(|ui| {
                        if ui.gel(tr("Valeur à 0", "Value 0")).clicked() {
                            self.sel.set(select::zero_rows(&dev.table, res));
                        }
                        if ui.gel(tr("En erreur", "In error")).clicked() {
                            let rows: Vec<usize> = res.iter().enumerate().filter(|(_, r)| !r.ok && res.len() == n).map(|(i, _)| i).collect();
                            self.sel.set(rows);
                        }
                    });
                    if !dev.groups.is_empty() {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(tr("Groupe :", "Group:"));
                            for g in &dev.groups {
                                if ui.gel_small(g.name.clone()).clicked() {
                                    let rows: Vec<usize> = dev.table.iter().enumerate().filter(|(_, c)| c.group == g.name).map(|(i, _)| i).collect();
                                    self.sel.set(rows);
                                }
                            }
                        });
                    }
                    ui.separator();
                    let c = &mut self.criteria;
                    ui.horizontal(|ui| {
                        ui.label("Zone");
                        for (z, label) in [("", tr("Toutes", "All")), ("holding", "Holding"), ("input", "Input"), ("coil", "Coil"), ("discrete", "Discrete")] {
                            ui.choice_value(&mut c.zone, z.to_string(), label);
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label(tr("Adresse de", "Address from"));
                        ui.add(egui::TextEdit::singleline(&mut c.from).align(egui::Align2::LEFT_CENTER).desired_width(70.0));
                        ui.label(tr("à", "to"));
                        ui.add(egui::TextEdit::singleline(&mut c.to).align(egui::Align2::LEFT_CENTER).desired_width(70.0));
                    });
                    ui.horizontal(|ui| {
                        ui.label(tr("Nom contient", "Name contains"));
                        ui.add(egui::TextEdit::singleline(&mut c.name).align(egui::Align2::LEFT_CENTER).desired_width(160.0));
                    });
                    if ui.add_enabled(!c.is_empty(), Gel::new(tr("Sélectionner ces lignes", "Select these rows"))).clicked() {
                        self.sel.set(c.rows(&dev));
                    }
                });
            }
            if let Some((by, _)) = self.sort {
                let name = match by {
                    view::SortBy::Name => tr("nom", "name"),
                    view::SortBy::Zone => "zone",
                    view::SortBy::Address => tr("adresse", "address"),
                    view::SortBy::Format => "type",
                    view::SortBy::Group => tr("groupe", "group"),
                    view::SortBy::Value => tr("valeur", "value"),
                };
                if ui.gel_small(format!("× {} {name}", tr("Tri :", "Sorted by"))).on_hover_text(tr("Revenir à l'ordre de la table", "Back to the table's order")).clicked() {
                    self.sort = None;
                }
            }
            if picked > 1 {
                ui.label(RichText::new(format!("{picked} {}", tr("sélectionnée(s)", "selected"))).strong());
                // rows of a folded group are selected too: say so before anything is deleted
                let shown = view::visible(&self.lines.1);
                let hidden = self.sel.rows.iter().filter(|i| !shown.contains(i)).count();
                if hidden > 0 && self.grouped {
                    ui.label(RichText::new(format!("({} {hidden} {})", tr("dont", "including"), tr("dans des groupes pliés", "in folded groups"))).color(orange()));
                }
                if ui.gel(tr("Comparer avant / après", "Compare before / after")).clicked() {
                    // added to the rows already there: other devices can be compared together
                    for c in self.sel.rows.iter().filter_map(|&i| dev.table.get(i)) {
                        let key = pin_key(id, c);
                        if !self.pins.contains(&key) {
                            self.pins.push(key);
                        }
                    }
                    self.cmp_open = true;
                }
                if ui.add(Gel::new(tr("Supprimer la sélection", "Delete selection")).stop()).clicked() {
                    delete = Some(self.sel.rows.clone());
                }
                if ui.gel(tr("Désélectionner", "Unselect")).clicked() {
                    self.sel.clear();
                }
            }
            if can_undo {
                let n = self.undo.last().map_or(0, |r| r.len());
                if ui.gel(format!("↶ {} ({n})", tr("Annuler la suppression", "Undo deletion"))).clicked() {
                    undo = true;
                }
            }
            // how the last reading went
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let ko = res.iter().filter(|r| !r.ok).count();
                if let Some(t) = self.rt.get(&id).and_then(|r| r.last).filter(|_| !live_here && !res.is_empty()) {
                    ui.add(egui::Label::new(RichText::new(format!("{} {}", tr("lue", "read"), ago(t.elapsed().as_secs()))).color(grey())).truncate());
                }
                if ko > 0 {
                    ui.label(RichText::new(format!("{ko} {}", tr("en erreur", "in error"))).color(red()));
                    style::status_icon(ui, "✘", red());
                }
                if ui.available_width() > 76.0 {
                    ui.add(egui::Label::new(RichText::new(format!("{} {}", dev.table.len(), tr("ligne(s)", "row(s)"))).color(grey())).truncate());
                }
            });
        });

        // Table
        let before = orig.table.clone();
        let lang = self.prefs.lang;
        let empty = dev.table.is_empty();
        if empty {
            self.empty_table_ui(ui, &mut dev, &mut adding);
        }
        let mut changed: HashMap<usize, String> = HashMap::new();
        if let Some(snap) = &self.snap {
            for (i, c) in dev.table.iter().enumerate() {
                let (Some(before), Some(Some(now))) = (snap.vals.get(&pin_key(id, c)), res.get(i).filter(|r| r.ok).map(|r| r.value.as_ref())) else { continue };
                if compare::changed(before, now) {
                    changed.insert(i, before.clone());
                }
            }
        }
        let grouped = self.grouped && !dev.groups.is_empty();
        let folded: HashSet<String> = self.folded.iter().filter(|(d, _)| *d == id).map(|(_, g)| g.clone()).collect();
        let key = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (id, dev.table.len(), grouped, self.sort.map(|(b, up)| (b as u8, up))).hash(&mut h);
            if grouped {
                let mut f: Vec<&String> = folded.iter().collect();
                f.sort();
                f.hash(&mut h);
                dev.groups.iter().for_each(|g| g.name.hash(&mut h));
                dev.table.iter().for_each(|c| c.group.hash(&mut h));
            }
            // a sort on the values waits for the first reading
            (self.sort.map(|s| s.0) == Some(view::SortBy::Value) && res.len() == dev.table.len()).hash(&mut h);
            h.finish()
        };
        if key != self.lines.0 {
            self.lines = (key, view::lines(&dev.table, res, &dev.groups, self.sort, grouped, &folded));
        }
        let lines = self.lines.1.clone();
        let opts = table::TableOpts { lines: &lines, sort: self.sort, lang, addr_mode: self.prefs.addr_mode, width_gen: self.width_gen, results: res, cols, mode: self.prefs.ui_mode, changed: &changed, write_on: self.write_on.contains(&id), history: self.rt.get(&id).map(|r| &r.history), selected: &self.sel.rows };
        let tout = if empty { Default::default() } else { table::table_ui(ui, &mut dev, &opts) };
        if let Some(all) = tout.check_all {
            self.sel.set(if all { 0..dev.table.len() } else { 0..0 });
        }
        let order = view::visible(&lines);
        if let Some((i, shift)) = tout.check {
            self.sel.check(i, shift, &order);
        }
        if let Some((i, shift, cmd)) = tout.click {
            self.sel.click(i, shift, cmd, &order);
            if !shift && !cmd && self.raw_dlg != Some((id, i)) {
                self.raw_dlg = Some((id, i));
                (self.peek, self.peek_ask) = (None, false);
            }
            if !shift && !cmd {
                self.side = Some(Side::Row);
            }
        }
        if let Some((rows, on)) = tout.check_group {
            for i in rows {
                if on {
                    self.sel.rows.insert(i);
                } else {
                    self.sel.rows.remove(&i);
                }
            }
        }
        if let Some(by) = tout.sort_by {
            self.sort = view::next_sort(self.sort, by);
        }
        if let Some(g) = tout.fold {
            if !self.folded.remove(&(id, g.clone())) {
                self.folded.insert((id, g));
            }
        }
        if let Some((i, bit, on)) = tout.set_bit {
            if let Some(mut c) = dev.table.get(i).cloned() {
                if let Some(n) = bit {
                    (c.bits, c.bit) = (true, Some(n as u8));
                    // a coil is one bit already: no bit number to show
                    if c.zone != "coil" {
                        c.name = format!("{} · bit {n}", c.name);
                    }
                }
                self.write_dlg = Some(WriteDlg { dev: id, check: Some(c), text: (on as u8).to_string(), gate: String::new(), verify: true, reversible: false, steps: None, busy: false, quick: true });
            }
        }
        if let Some(i) = tout.open_raw {
            self.sel.click(i, false, false, &order);
            self.raw_dlg = Some((id, i));
            self.side = Some(Side::Row);
            (self.peek, self.peek_ask) = (None, false);
        }
        if let Some(i) = tout.write_row {
            if let Some(c) = dev.table.get(i) {
                self.write_dlg = Some(WriteDlg { dev: id, check: Some(c.clone()), text: String::new(), gate: String::new(), verify: true, reversible: false, steps: None, busy: false, quick: false });
            }
        }
        if let Some((from, to)) = tout.moved {
            // the dropped row takes the place and group of the target row; results move with it
            if to < dev.table.len() && from < dev.table.len() && from != to {
                let g = dev.table[to].group.clone();
                move_row(&mut dev.table, from, to);
                dev.table[to].group = g;
                if let Some(rt) = self.rt.get_mut(&id) {
                    if rt.results.len() == dev.table.len() {
                        move_row(&mut rt.results, from, to);
                    }
                }
                self.sel.clear();
                self.raw_dlg = None;
                self.lines.0 = 0;
            }
        }
        if let Some(rows) = delete {
            if rows.len() > select::CONFIRM_ABOVE {
                self.confirm = Some(Confirm::DeleteRows(id, rows));
            } else {
                let results = self.rt.get_mut(&id).map(|r| &mut r.results);
                select::remember(&mut self.undo, select::remove_rows(id, &mut dev.table, results, &rows));
                self.sel.clear();
                self.raw_dlg = None;
            }
        }
        if undo {
            if let Some(removed) = self.undo.pop() {
                let results = self.rt.get_mut(&id).map(|r| &mut r.results);
                select::restore_rows(&mut dev.table, results, removed);
                self.sel.clear();
                self.raw_dlg = None;
            }
        }

        // Save the changes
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
        if adding {
            self.import_csv_for(id);
        }
    }

    /// The ways to fill the table. `import`: set when a CSV file must be asked for (once the edits
    /// of this frame are saved).
    fn add_menu(&mut self, ui: &mut egui::Ui, dev: &mut Device, import: &mut bool) {
        ui.gel_menu(tr("+ Ajouter des lignes", "+ Add rows"), |ui| {
            if ui.gel(tr("Une ligne à la main", "One row by hand")).clicked() {
                dev.table.push(new_check(dev.table.len() + 1));
                ui.close();
            }
            if ui.gel(tr("Scanner la table de l'appareil…", "Scan the device table…")).clicked() {
                self.explore = Some(dev.id);
                ui.close();
            }
            if ui.gel(tr("Appliquer un profil…", "Apply a profile…")).clicked() {
                self.profiles.open();
                ui.close();
            }
            if ui.gel(tr("Importer un fichier CSV…", "Import a CSV file…")).clicked() {
                ui.close();
                *import = true;
            }
            ui.separator();
            if ui.add_enabled(!dev.table.is_empty(), Gel::new(tr("Enregistrer cette table comme profil…", "Save this table as a profile…"))).clicked() {
                self.profiles.save_table(Profile::from_device(&dev.name, dev));
                ui.close();
            }
        });
    }

    /// What the table shows: mode, columns, notation of the addresses.
    fn columns_menu(&mut self, ui: &mut egui::Ui, hidden: &[&'static str]) {
        let lang = self.prefs.lang;
        ui.gel_popover(lang.pick("Colonnes", "Columns"), |ui| {
            let mut changed = false;
            ui.horizontal(|ui| {
                for (m, fr, en) in [(UiMode::Simple, "Simplifié", "Simple"), (UiMode::Expert, "Expert", "Expert"), (UiMode::Custom, "Personnalisé", "Custom")] {
                    changed |= ui.choice_value(&mut self.prefs.ui_mode, m, lang.pick(fr, en)).changed();
                }
            });
            if self.prefs.ui_mode == UiMode::Custom {
                let cc = &mut self.prefs.custom_cols;
                for (flag, fr, en) in [(&mut cc.unit, "Unité à part", "Unit on its own"), (&mut cc.trend, "Tendance", "Trend"), (&mut cc.addr, "Adresse", "Address"), (&mut cc.zone, "Zone", "Zone"), (&mut cc.fmt, "Format", "Format"), (&mut cc.scale, "Coef. et décalage", "Scale and offset"), (&mut cc.group, "Groupe", "Group"), (&mut cc.raw, "Brut", "Raw")] {
                    changed |= ui.gel_check(flag, lang.pick(fr, en)).changed();
                }
            }
            ui.separator();
            changed |= ui.gel_check(&mut self.prefs.hide_empty, lang.pick("Masquer les colonnes vides", "Hide empty columns")).changed();
            if !hidden.is_empty() {
                let names: Vec<&str> = hidden.iter().map(|k| table::col_name(k, lang)).collect();
                ui.label(RichText::new(format!("{} {}", lang.pick("Masquées :", "Hidden:"), names.join(", "))).color(grey()).small());
            }
            if changed {
                self.prefs.save();
            }
        });
    }

    /// Table without rows: the ways to fill it, the most useful in front of an unknown device first.
    fn empty_table_ui(&mut self, ui: &mut egui::Ui, dev: &mut Device, import: &mut bool) {
        ui.add_space((ui.available_height() * 0.16).max(12.0));
        ui.vertical_centered(|ui| {
            ui.label(RichText::new(tr("Que lire sur cet appareil ?", "What should be read on this device?")).family(style::semibold()).size(18.0));
            ui.add_space(6.0);
            let size = egui::vec2(360.0, 34.0);
            if ui.add(Gel::new(tr("Scanner sa table (lecture seule)", "Scan its table (read-only)")).primary().min_size(size)).clicked() {
                self.explore = Some(dev.id);
            }
            if ui.add(Gel::new(tr("Appliquer un profil…", "Apply a profile…")).min_size(size)).clicked() {
                self.profiles.open();
            }
            if ui.add(Gel::new(tr("Importer un fichier CSV…", "Import a CSV file…")).min_size(size)).clicked() {
                *import = true;
            }
            if ui.add(Gel::new(tr("Ajouter une ligne à la main", "Add a row by hand")).min_size(size)).clicked() {
                dev.table.push(new_check(1));
            }
        });
    }

    /// Connection summary of the selected device, for its title and the link panel.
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
                    (format!("{} {} · {} {}", tr("Port série ouvert :", "Serial port open:"), self.port_labels.get(&d.conn.serial).cloned().unwrap_or_else(|| d.conn.serial.clone()), d.conn.baud, d.conn.byte_format()), green())
                } else {
                    (format!("{} {} · {}", tr("Port série", "Serial port"), self.port_labels.get(&d.conn.serial).cloned().unwrap_or_else(|| d.conn.serial.clone()), tr("pas encore vérifié", "not checked yet")), grey())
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

    /// "Link settings and status" panel: settings in use (checked) and link diagnostics.
    /// Returns `true` if the user asks to reset the counters.
    fn config_panel(&self, ui: &mut egui::Ui, conn: &mut Conn, id: u64, edit: &mut bool) -> bool {
        let mut reset = false;
        let checks = conn.check(&self.serial_ports);
        let (bad, warn) = (checks.iter().filter(|c| c.level == Level::Bad).count(), checks.iter().filter(|c| c.level == Level::Warn).count());
        let rt = self.rt.get(&id);
        let st = self.status_of(id);
        {
            // ---- Settings in use
            ui.horizontal(|ui| {
                ui.label(RichText::new(tr("Réglages", "Settings")).family(style::semibold()));
                if bad > 0 {
                    style::status_text(ui, "✘", red(), format!("{bad} {}", tr("à corriger", "to fix")), true);
                } else if warn > 0 {
                    style::status_text(ui, "!", orange(), format!("{warn} {}", tr("à vérifier", "to check")), true);
                } else {
                    style::status_text(ui, "✔", green(), tr("cohérents", "consistent"), true);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let pal = style::pal();
                    let label = RichText::new(if *edit { tr("Terminer", "Done") } else { tr("Modifier", "Edit") }).size(12.0).family(style::semibold());
                    let b = if *edit { Gel::new(label.color(pal.on_accent)).fill(pal.accent) } else { Gel::new(label.color(pal.accent)) };
                    if ui.add(b.small()).clicked() {
                        *edit = !*edit;
                    }
                });
            });
            if *edit {
                conn_form(ui, conn, &self.serial_ports, &self.port_labels, id);
            } else {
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

            // ---- Link diagnostics
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(tr("État de la liaison", "Link status")).family(style::semibold()));
                if ui.gel_small(tr("Remettre à zéro", "Reset")).on_hover_text(tr("Remet les compteurs à zéro", "Resets the counters")).clicked() {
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
                let (st_txt, st_col) = if unstable && st == Status::Online { (tr("instable (réponses perdues)", "unstable (lost answers)"), orange()) } else { (st.label(), st.color()) };
                ui.label(RichText::new(tr("État", "Status")).color(grey()));
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    aqua::dot(ui, st_col, 10.0);
                    ui.label(RichText::new(st_txt).family(style::semibold()).color(st_col));
                });
                ui.end_row();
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
                    row(ui, tr("Temps de réponse", "Response time"), RichText::new(format!("{} ({} {}, max {})", fmt_ms(d.last_avg_ms), tr("moy.", "avg"), fmt_ms(avg), fmt_ms(d.max_avg_ms))).strong());
                    row(ui, tr("Dernier tour", "Last cycle"), RichText::new(format!("{} {} {}", d.last_rows, tr("ligne(s) en", "row(s) in"), fmt_ms(d.last_cycle_ms))));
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
                            ui.label(RichText::new(format!("{} {} {n} ({pct:.0}{}){tail}", n - fails, tr("sur", "out of"), tr(" %", "%"))).family(style::semibold()).color(col));
                        });
                        quality_cells(ui, d, 9.0);
                    });
                    ui.end_row();
                }
                if d.requests > 0 {
                    // A Modbus exception proves the device answers: it is not a link failure.
                    let answered = d.ok + d.exceptions;
                    let rate = 100.0 * answered as f64 / d.requests as f64;
                    let color = if rate >= 99.0 { green() } else if rate >= 90.0 { orange() } else { red() };
                    row(ui, tr("Depuis le début", "Since the start"), RichText::new(format!("{answered} {} {} {} ({rate:.1}{})", tr("sur", "of"), d.requests, tr("requêtes", "requests"), tr(" %", "%"))).color(color).strong());
                    if d.timeouts + d.other > 0 {
                        row(ui, tr("Erreurs de liaison", "Link errors"), RichText::new(format!("{} {} · {} {}", d.timeouts, tr("délai(s) dépassé(s)", "timeout(s)"), d.other, tr("autre(s) (trame, CRC…)", "other (frame, CRC…)"))).color(red()));
                    }
                    if d.exceptions > 0 {
                        row(ui, tr("Adresses refusées", "Rejected addresses"), RichText::new(format!("{} {}", d.exceptions, tr("exception(s) Modbus (ligne invalide ?)", "Modbus exception(s) (invalid row?)"))).color(orange()));
                    }
                }
                if d.reconnects > 0 {
                    row(ui, tr("Reconnexions", "Reconnections"), RichText::new(format!("{}", d.reconnects)).color(orange()));
                }
                if d.conn_errors > 0 {
                    row(ui, tr("Échecs de connexion", "Connection failures"), RichText::new(format!("{}", d.conn_errors)).color(red()));
                }
                if let Some((e, t)) = &d.last_error {
                    // the message can be very long (system error): cut to the panel width,
                    // full text on hover, so the window does not grow
                    let full = format!("{e} ({})", ago(t.elapsed().as_secs()));
                    ui.label(RichText::new(tr("Dernière erreur", "Last error")).color(grey()));
                    ui.add(egui::Label::new(RichText::new(&full).color(red()).family(style::semibold())).truncate()).on_hover_text(&full);
                    ui.end_row();
                }
                if let Some(t) = rt.and_then(|r| r.last) {
                    row(ui, tr("Dernière lecture", "Last read"), RichText::new(ago(t.elapsed().as_secs())).color(grey()));
                }
            });
        }
        ui.add_space(2.0);
        reset
    }

    /// "Add a device" wizard: 1 · Link, 2 · Settings, 3 · Test.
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
        OsWindow::new(tr("Ajouter un appareil", "Add a device")).id_salt("add").open(&mut open).resizable(false).default_width(570.0).show(ctx, |ui| {
            ui.set_width(540.0);
            // ---- step bar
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
                                if ui.gel(tr("↻ Actualiser les ports", "↻ Refresh ports")).clicked() {
                                    refresh = true;
                                }
                                ui.label(RichText::new(tr("Le nom vient du fabricant de l'adaptateur (USB).", "The name comes from the adapter's manufacturer (USB).")).small().color(pal.mute));
                            });
                        }
                    });
                    ui.add_space(6.0);
                    egui::Frame::new().fill(pal.sel).corner_radius(10).inner_margin(egui::Margin::symmetric(12, 8)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(tr("Si les valeurs lues sont décalées d'un cran, change « Adresses » plus tard dans le volet « Liaison » de l'appareil.", "If the values read are off by one, change “Addresses” later in the “Link” panel of the device.")).small());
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
                        ui.add(egui::TextEdit::singleline(&mut name).align(egui::Align2::LEFT_CENTER).hint_text(tr("ex : Compteur atelier", "e.g. Workshop meter")).desired_width(280.0));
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
                if ui.gel(tr("Annuler", "Cancel")).clicked() {
                    cancel = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let primary = |t: &str| Gel::new(RichText::new(t).color(pal.on_accent).family(style::semibold())).fill(pal.accent);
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
                            if ui.add_enabled(!busy, Gel::new(tr("Relancer le test", "Retest"))).clicked() {
                                run_test = true;
                            }
                        }
                    }
                    if step > 1 && ui.gel(tr("Retour", "Back")).clicked() {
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
        // ---- Add-device wizard (3 steps: link, settings, test)
        if self.add_open {
            self.wizard(ctx);
        }

        // ---- Scan
        if self.scan_open {
            let mut open = true;
            let devices: Vec<Conn> = self.project.devices.iter().map(|d| d.conn.clone()).collect();
            let exists = |c: &Conn| devices.iter().any(|d| d.same_target(c));
            let env = finder::Env { ports: &self.serial_ports, labels: &self.port_labels, exists: &exists };
            let action = finder::window(ctx, &mut open, &mut self.finder, &env);
            match action {
                finder::Action::None => {}
                finder::Action::RefreshPorts => {
                    self.serial_ports = list_serial_ports();
                    self.port_labels = serial_port_labels();
                }
                finder::Action::Add(list) => {
                    let (mut n_dev, mut n_rows) = (0, 0);
                    for (f, rows) in list {
                        if let Some(id) = self.project.add_found(&f) {
                            n_dev += 1;
                            n_rows += rows.len();
                            if let Some(d) = self.project.device_mut(id) {
                                d.table.extend(rows);
                            }
                            self.rt.entry(id).or_default().status = Some(Status::Detected);
                            self.selected.get_or_insert(id);
                        }
                    }
                    if n_dev > 0 {
                        self.mark_dirty();
                    }
                    self.status = format!("{n_dev} {}, {n_rows} {}.", tr("appareil(s) ajouté(s)", "device(s) added"), tr("ligne(s) de table", "table row(s)"));
                }
            }
            self.scan_open = open;
        }

        // ---- Scan the device table
        if let Some(id) = self.explore {
            let mut open = true;
            let base = self.project.device(id).map(|d| d.conn.address_base.min(1) as u32).unwrap_or(0);
            match explore::window(ctx, &mut open, &mut self.ex, id, base, (green(), red(), orange(), grey())) {
                explore::Action::Start => self.start_explore(ctx, id),
                explore::Action::Reread => self.start_reread(ctx, id),
                explore::Action::Add(rows) => {
                    let added = self.append_rows(id, rows);
                    self.status = format!("{} {added} {}", tr("Scan :", "Scan:"), tr("ligne(s) ajoutée(s) à la table.", "row(s) added to the table."));
                    self.ex.result_dev = None;
                    self.explore = None;
                }
                explore::Action::ApplyProfile(p) => {
                    self.selected = Some(id);
                    self.apply_profile(&p);
                    self.ex.result_dev = None;
                    self.explore = None;
                }
                explore::Action::None => {}
            }
            if !open {
                // closing the window stops a running scan (the partial result stays available)
                self.ex.stop();
                self.explore = None;
            }
        }

        // ---- Device profiles
        let device = self.selected.and_then(|id| self.project.device(id));
        for action in self.profiles.show(ctx, device, &self.project.templates, self.prefs.lang) {
            match action {
                profiles::Action::Apply(p) => self.apply_profile(&p),
                profiles::Action::DeleteTemplate(i) => {
                    if i < self.project.templates.len() {
                        self.project.templates.remove(i);
                        self.mark_dirty();
                    }
                }
                profiles::Action::Status(m) => self.status = m,
            }
        }

        // ---- Enlarged curve
        if let Some((id, key)) = self.trend_dlg.clone() {
            let row = self.project.device(id).and_then(|d| d.table.iter().find(|c| history::Key::of(c) == key));
            let (name, unit) = row.map(|c| (c.name.clone(), c.unit.clone())).unwrap_or_default();
            let mut open = self.project.device(id).is_some();
            let history = self.rt.get(&id).map(|r| &r.history);
            if let Some(csv) = trend::window(ctx, &mut open, &name, &unit, history, &key, self.prefs.lang) {
                if let Some(path) = rfd::FileDialog::new().add_filter("CSV", &["csv"]).set_file_name("regbee-trend.csv").save_file() {
                    self.status = match std::fs::write(&path, csv) {
                        Ok(()) => format!("{} {}", tr("Courbe exportée :", "Trend exported:"), path.display()),
                        Err(e) => format!("{} {e}", tr("Export impossible :", "Export failed:")),
                    };
                }
            }
            if !open {
                self.trend_dlg = None;
            }
        }

        // ---- Frame decoder
        if self.hex_open {
            let mut open = true;
            OsWindow::new(tr("Décodeur de trame hexa", "Hex frame decoder")).open(&mut open).default_width(760.0).show(ctx, |ui| self.hex_ui(ui));
            self.hex_open = open;
        }

        // ---- Confirmations
        if let Some(c) = &self.confirm {
            let (text, act): (String, u8) = match c {
                Confirm::DeleteDevice(id) => (format!("{} {} {}", tr("Supprimer", "Delete"), quoted(self.project.device(*id).map(|d| d.name.clone()).unwrap_or_default()), tr("et sa table d'échange ?", "and its exchange table?")), 0),
                Confirm::DeleteRows(_, rows) => (format!("{} {} {}", tr("Supprimer", "Delete"), rows.len(), tr("lignes de la table ?", "rows from the table?")), 2),
                Confirm::NewProject => (tr("Vider la liste d'appareils ? (la sauvegarde automatique précédente est conservée dans projet.bak.json)", "Clear the device list? (the previous autosave is kept in projet.bak.json)").into(), 1),
            };
            let mut close = false;
            let mut yes = false;
            let mut open = true;
            OsWindow::new(tr("Confirmation", "Confirmation")).id_salt("confirm").open(&mut open).resizable(false).show(ctx, |ui| {
                ui.label(text);
                ui.horizontal(|ui| {
                    if ui.add(Gel::new(tr("Oui", "Yes")).stop()).clicked() {
                        yes = true;
                        close = true;
                    }
                    if ui.gel(tr("Annuler", "Cancel")).clicked() {
                        close = true;
                    }
                });
            });
            // closing the confirmation window means "Cancel"
            if !open {
                close = true;
            }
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
                    (2, Some(Confirm::DeleteRows(id, rows))) => {
                        if let Some(d) = self.project.device_mut(id) {
                            let results = self.rt.get_mut(&id).map(|r| &mut r.results);
                            select::remember(&mut self.undo, select::remove_rows(id, &mut d.table, results, &rows));
                            self.sel.clear();
                            self.raw_dlg = None;
                            self.sync_live();
                            self.mark_dirty();
                        }
                    }
                    _ => {
                        self.undo.clear();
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
        let st = &mut self.hex_dec;
        ui.horizontal(|ui| {
            ui.choice_value(&mut st.dec2hex, false, tr("Hexa → Décimal", "Hex → Decimal"));
            ui.choice_value(&mut st.dec2hex, true, tr("Décimal → Hexa", "Decimal → Hex"));
        });
        ui.add_space(4.0);
        format_box(ui, st);
        ui.add_space(6.0);
        if st.dec2hex {
            ui.label(tr("Valeur décimale attendue (valeur affichée, après coefficient et décalage) :", "Expected decimal value (displayed value, after coefficient and offset):"));
            ui.add(egui::TextEdit::singleline(&mut st.dec_text).align(egui::Align2::LEFT_CENTER).desired_width(f32::INFINITY).font(egui::FontId::monospace(16.0)).hint_text("123.456"));
            dec2hex_view(ui, st);
            return;
        }
        ui.label(tr("Trame Modbus (TCP, RTU avec CRC, PDU) ou valeur hexa seule :", "Modbus frame (TCP, RTU with CRC, PDU) or a plain hex value:"));
        ui.add(egui::TextEdit::multiline(&mut self.hex).desired_rows(2).desired_width(f32::INFINITY).font(egui::FontId::monospace(15.0)).hint_text("42 F6 E9 79   ·   01 03 04 42 F6 E9 79 …"));
        if self.hex.trim().is_empty() {
            return;
        }
        let bytes = match parse_hex(&self.hex) {
            Ok(b) => b,
            Err(e) => {
                style::status_text(ui, "✘", red(), e, false);
                return;
            }
        };
        // a real frame (MBAP header, valid RTU CRC or PDU); otherwise a single value
        match parse_frame(&bytes).ok().filter(|f| f.function.is_some()) {
            Some(f) => {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(format!("{} {}", tr("Trame :", "Frame:"), f.kind)).strong());
                    if let Some(u) = f.unit {
                        ui.label(format!("{} {u}", tr("esclave", "slave")));
                    }
                    if let Some(c) = f.function {
                        ui.label(format!("{} 0x{c:02X}", tr("fonction", "function")));
                    }
                    if let Some(ok) = f.crc_ok {
                        ui.label(RichText::new(if ok { tr("CRC valide", "CRC valid") } else { tr("CRC INVALIDE", "CRC INVALID") }).color(if ok { green() } else { red() }));
                    }
                });
                match f.payload {
                    Payload::Registers(regs) => {
                        ui.horizontal(|ui| {
                            ui.label(format!("{} {}", tr("Registres :", "Registers:"), regs.iter().map(|r| format!("{r:04X}")).collect::<Vec<_>>().join(" ")));
                            if regs.len() > 1 {
                                ui.label(RichText::new(tr("· commencer au registre", "· start at register")).color(grey()));
                                ui.add(egui::DragValue::new(&mut st.skip).range(0..=regs.len() - 1).prefix("n° ").custom_formatter(|v, _| format!("{}", v as usize + 1)).custom_parser(|t| t.trim().parse::<f64>().ok().map(|v| v - 1.0)));
                            }
                        });
                        let regs = &regs[st.skip.min(regs.len())..];
                        match regbee::conv::pattern_from_regs(regs, st.bits) {
                            Some(pat) => {
                                hex2dec_view(ui, st, pat, false);
                                all_formats(ui, regs, st);
                            }
                            None => {
                                style::status_text(ui, "✘", red(), format!("{} {} {}", tr("pas assez d'octets pour", "not enough bytes for"), st.bits, tr("bits à partir de ce registre", "bits from this register")), false);
                            }
                        }
                    }
                    Payload::Bits(b) => {
                        ui.label(RichText::new(tr("Bobines / entrées TOR lues (n° 0 = première adresse demandée) :", "Coils / discrete inputs read (no. 0 = first address requested):")).strong());
                        bits::list_grid(ui, "hex_coils", &b);
                    }
                    Payload::Exception(c) => {
                        ui.label(RichText::new(format!("{} 0x{c:02X}{} {}", tr("Réponse d'exception", "Exception response"), colon(), regbee::protocol::exception_name(c))).color(red()));
                    }
                    Payload::Request { fc, address, quantity } => {
                        ui.label(format!("{} FC{fc:02}{} {} {address}, {} {quantity}", tr("Requête", "Request"), colon(), tr("adresse", "address"), tr("quantité", "quantity")));
                    }
                    Payload::Other(d) => {
                        ui.label(format!("{} ({} {})", tr("Fonction non décodable", "Function cannot be decoded"), d.len(), tr("octets", "bytes")));
                    }
                }
            }
            None => match regbee::conv::parse_hex_value(&self.hex, st.bits) {
                Ok(pat) => {
                    if let Some(new) = hex2dec_view(ui, st, pat, true) {
                        self.hex = regbee::conv::hex_grouped(new, st.bits);
                    }
                    if st.bits >= 16 {
                        all_formats(ui, &regbee::conv::regs_from_pattern(pat, st.bits), st);
                    }
                }
                Err(e) => {
                    style::status_text(ui, "✘", red(), e, false);
                    if bytes.len() > (st.bits / 8) as usize {
                        ui.label(RichText::new(tr("Ce n'est pas non plus une trame Modbus reconnue (en-tête TCP, RTU avec CRC valide ou PDU) : choisis une taille plus grande, ou vérifie la trame.", "Nor is it a recognised Modbus frame (TCP header, RTU with a valid CRC, or PDU): choose a larger size, or check the frame.")).small().color(grey()));
                    }
                }
            },
        }
    }
}

/// Rows of the shortcuts window: keys as the system shows them (⌘N on macOS, Ctrl+N elsewhere).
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
            (ctx.format_shortcut(&KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::A)), t("Table : tout sélectionner", "Table: select all")),
            (t("Suppr / Retour arrière", "Delete / Backspace").to_string(), t("Table : supprimer les lignes sélectionnées", "Table: delete the selected rows")),
            (ctx.format_shortcut(&KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::Z)), t("Table : annuler la suppression", "Table: undo the deletion")),
        (shortcut_text(ctx, &SC_HELP), t("Documentation", "Documentation")),
        (quit, t("Quitter", "Quit")),
    ]
}

fn shortcut_text(ctx: &egui::Context, sc: &KeyboardShortcut) -> String {
    ctx.format_shortcut(sc).replace("Slash", "/")
}

/// "12 s ago", in the UI language.
fn ago(secs: u64) -> String {
    tr("il y a {} s", "{} s ago").replace("{}", &secs.to_string())
}

/// Link settings form: one row per setting (status icon, label, field and note).
fn conn_form(ui: &mut egui::Ui, conn: &mut Conn, ports: &[String], labels: &std::collections::HashMap<String, String>, id: u64) {
    let pal = style::pal();
    let serial = conn.link == Link::Serial;
    let checks = conn.check(ports);
    // Index of each setting in the list of checks.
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
                ui.choice_value(&mut conn.link, Link::Tcp, "Modbus TCP");
                ui.choice_value(&mut conn.link, Link::RtuTcp, tr("RTU sur TCP (passerelle)", "RTU over TCP (gateway)"));
                ui.choice_value(&mut conn.link, Link::Serial, tr("Série RTU (RS-485)", "Serial RTU (RS-485)"));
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
                        ui.choice_value(&mut conn.serial, p.clone(), pname(p));
                    }
                });
                if !detected {
                    ui.add(egui::TextEdit::singleline(&mut conn.serial).align(egui::Align2::LEFT_CENTER).desired_width(270.0).hint_text("COM3, /dev/ttyUSB0…"));
                }
            }, port_note);
            row(ui, i_b, tr("Vitesse", "Speed"), &mut |ui| {
                ui.horizontal(|ui| {
                    egui::ComboBox::from_id_salt(("f_baud", id)).width(170.0).selected_text(format!("{} baud", conn.baud)).show_ui(ui, |ui| {
                        for b in [1200u32, 2400, 4800, 9600, 19200, 38400, 57600, 115200, 230400] {
                            ui.choice_value(&mut conn.baud, b, format!("{b} baud"));
                        }
                    });
                    // any speed, for devices outside the usual values
                    ui.add(egui::DragValue::new(&mut conn.baud).range(300..=4_000_000).speed(100.0)).on_hover_text(tr("Autre vitesse : tape la valeur", "Other speed: type the value"));
                });
            }, None);
            row(ui, i_c, tr("Format des octets", "Byte format"), &mut |ui| {
                serial_format_ui(ui, conn, ("f", id));
            }, None);
        } else {
            row(ui, i_a, tr("Adresse IP ou nom", "IP address or name"), &mut |ui| {
                ui.add(egui::TextEdit::singleline(&mut conn.host).align(egui::Align2::LEFT_CENTER).desired_width(270.0));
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
                    ui.choice_value(&mut conn.address_base, 0, tr("Commence à 0", "Starts at 0"));
                    ui.choice_value(&mut conn.address_base, 1, tr("Commence à 1", "Starts at 1"));
                });
            });
        }, Some(tr("Convention Modbus : l'adresse saisie est envoyée telle quelle. Si les valeurs sont décalées d'un cran, essaie « Commence à 1 ».", "Modbus convention: the address you type is sent as is. If values are off by one, try “Starts at 1”.").to_string()));
    });
}

/// Decoder format: size, type, byte order, scaling.
fn format_box(ui: &mut egui::Ui, st: &mut DecodeSettings) {
    use regbee::conv::NumKind;
    egui::Grid::new("dec_fmt").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
        ui.label(RichText::new(tr("Taille", "Size")).color(grey()));
        ui.horizontal(|ui| {
            for (b, fr, en) in [(8u32, "8 bits (octet)", "8 bits (byte)"), (16, "16 bits (1 registre)", "16 bits (1 register)"), (32, "32 bits (2 registres)", "32 bits (2 registers)"), (64, "64 bits (4 registres)", "64 bits (4 registers)")] {
                ui.add_enabled_ui(st.kind != NumKind::Float || b >= 32, |ui| {
                    ui.choice_value(&mut st.bits, b, tr(fr, en));
                });
            }
        });
        ui.end_row();
        ui.label(RichText::new(tr("Type", "Type")).color(grey()));
        ui.horizontal(|ui| {
            ui.choice_value(&mut st.kind, NumKind::Unsigned, tr("Non signé", "Unsigned"));
            ui.choice_value(&mut st.kind, NumKind::Signed, tr("Signé", "Signed"));
            ui.choice_value(&mut st.kind, NumKind::Float, "Float");
        });
        ui.end_row();
        ui.label(RichText::new(tr("Ordre des octets", "Byte order")).color(grey()));
        ui.horizontal(|ui| {
            ui.add_enabled_ui(st.bits >= 16, |ui| {
                for o in ByteOrder::ALL {
                    ui.choice_value(&mut st.order, o, format!("{o:?}").to_uppercase()).on_hover_text(o.label());
                }
            });
            if st.bits == 8 {
                ui.label(RichText::new(tr("(sans objet sur un seul octet)", "(not applicable to a single byte)")).small().color(grey()));
            }
        });
        ui.end_row();
        ui.label(RichText::new(tr("Mise à l'échelle", "Scaling")).color(grey()));
        ui.horizontal(|ui| {
            ui.label(tr("valeur = brute ×", "value = raw ×"));
            ui.add(egui::DragValue::new(&mut st.scale).speed(0.01).max_decimals(9));
            ui.label("+");
            ui.add(egui::DragValue::new(&mut st.offset).speed(0.01).max_decimals(9));
            if st.scale != 1.0 || st.offset != 0.0 {
                if ui.add(Gel::new(tr("Remettre 1 et 0", "Reset to 1 and 0")).small()).clicked() {
                    st.scale = 1.0;
                    st.offset = 0.0;
                }
            }
        });
        ui.end_row();
    });
    // floats exist only in 32 / 64 bits
    if st.kind == NumKind::Float && st.bits < 32 {
        st.bits = 32;
    }
    ui.label(RichText::new(regbee::conv::range_text(st.bits, st.kind)).small().color(grey()));
}

/// Hex → decimal result, byte details and bit grid.
/// Returns the new pattern when a bit was clicked (editable grid only).
fn hex2dec_view(ui: &mut egui::Ui, st: &mut DecodeSettings, pattern: u64, editable: bool) -> Option<u64> {
    use regbee::conv;
    let bits = st.bits;
    let logical = conv::reorder(pattern, bits, st.order);
    let raw = match conv::decode_logical(logical, bits, st.kind) {
        Ok(r) => r,
        Err(e) => {
            style::status_text(ui, "✘", red(), e, false);
            return None;
        }
    };
    let finite = raw.as_f64().is_finite();
    let shown = if finite { conv::scaled(&raw, st.scale, st.offset) } else { raw.to_string() };
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new(tr("Valeur finale :", "Final value:")).color(grey()));
        ui.label(RichText::new(&shown).monospace().size(22.0).strong());
        if ui.add(Gel::new(tr("Copier", "Copy")).small()).clicked() {
            ui.ctx().copy_text(shown.clone());
        }
    });
    ui.horizontal(|ui| {
        ui.label(tr("Valeur attendue :", "Expected value:"));
        ui.add(egui::TextEdit::singleline(&mut st.expected).align(egui::Align2::LEFT_CENTER).desired_width(130.0));
        ui.label(tr("± tolérance", "± tolerance"));
        ui.add(egui::DragValue::new(&mut st.tolerance).speed(0.001).min_decimals(0));
        if !st.expected.trim().is_empty() {
            let ver = compare(&raw.to_value(), &st.expected, st.tolerance, st.scale, st.offset);
            if ver.is_ok() {
                style::status_text(ui, "✔", green(), tr("identique", "identical"), true);
            } else {
                style::status_text(ui, "✘", red(), ver.message(), true);
            }
        }
    });
    details(ui, &raw, pattern, bits, st.order);
    ui.add_space(6.0);
    ui.label(RichText::new(if editable { tr("Bits (valeur logique) : clique pour basculer", "Bits (logical value): click to toggle") } else { tr("Bits (valeur logique)", "Bits (logical value)") }).family(style::semibold()));
    let clicked = bits::number_grid(ui, "hex_bits", logical, bits, editable, &|r| word_label(r, bits));
    clicked.map(|i| conv::reorder(logical ^ (1u64 << i), bits, st.order))
}

/// Name of a bit-grid row (logical value: most significant on top). It is not the
/// register number on the wire, which depends on the byte order (in CDAB the high word
/// comes in the 2nd register).
fn word_label(r: u32, bits: u32) -> Option<String> {
    let words = bits / 16;
    (words > 1).then(|| match r {
        0 => tr("Mot fort", "High word").to_string(),
        r if r + 1 == words => tr("Mot faible", "Low word").to_string(),
        r => format!("{} {}", tr("Mot", "Word"), words - r),
    })
}

/// Raw value, bytes on the wire, binary.
fn details(ui: &mut egui::Ui, raw: &regbee::conv::Raw, pattern: u64, bits: u32, order: ByteOrder) {
    use regbee::conv;
    egui::Grid::new("dec_details").num_columns(2).spacing([12.0, 2.0]).show(ui, |ui| {
        ui.label(RichText::new(tr("Valeur brute", "Raw value")).small().color(grey()));
        ui.label(RichText::new(raw.to_string()).monospace());
        ui.end_row();
        ui.label(RichText::new(format!("{} ({})", tr("Octets sur le fil", "Bytes on the wire"), if bits == 8 { "—".to_string() } else { format!("{order:?}").to_uppercase() })).small().color(grey()));
        ui.label(RichText::new(conv::hex_grouped(pattern, bits)).monospace());
        ui.end_row();
        ui.label(RichText::new(tr("Binaire", "Binary")).small().color(grey()));
        ui.label(RichText::new(conv::bin_grouped(pattern, bits)).monospace());
        ui.end_row();
    });
}

/// Decimal → hex: pattern to look for in the frame, and editable bits.
fn dec2hex_view(ui: &mut egui::Ui, st: &mut DecodeSettings) {
    use regbee::conv;
    if st.dec_text.trim().is_empty() {
        return;
    }
    let e = match conv::encode_text(&st.dec_text, st.bits, st.kind, st.order, st.scale, st.offset) {
        Ok(e) => e,
        Err(err) => {
            style::status_text(ui, "✘", red(), err, false);
            return;
        }
    };
    let bits = st.bits;
    let hexs = format!("0x{}", conv::hex_grouped(e.pattern, bits).replace(' ', ""));
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new(tr("Hexa attendu dans la trame :", "Hex expected in the frame:")).color(grey()));
        ui.label(RichText::new(&hexs).monospace().size(22.0).strong());
        if ui.add(Gel::new(tr("Copier", "Copy")).small()).clicked() {
            ui.ctx().copy_text(hexs.clone());
        }
    });
    if !e.exact {
        let relu = conv::scaled(&e.stored, st.scale, st.offset);
        let msg = if st.kind == conv::NumKind::Float { tr("Précision float limitée : se relit", "Limited float precision: reads back as") } else { tr("Pas représentable exactement : arrondi, se relit", "Not exactly representable: rounded, reads back as") };
        ui.label(RichText::new(format!("! {msg} {relu}")).color(orange()));
    }
    details(ui, &e.stored, e.pattern, bits, st.order);
    ui.add_space(6.0);
    ui.label(RichText::new(tr("Bits (valeur logique) : clique pour basculer", "Bits (logical value): click to toggle")).family(style::semibold()));
    let logical = conv::reorder(e.pattern, bits, st.order);
    if let Some(i) = bits::number_grid(ui, "dec_bits", logical, bits, true, &|r| word_label(r, bits)) {
        let nl = logical ^ (1u64 << i);
        match conv::decode_logical(nl, bits, st.kind) {
            Ok(r) if r.as_f64().is_finite() => st.dec_text = conv::scaled(&r, st.scale, st.offset).replace(' ', ""),
            // NaN / infinity: no decimal form, switch to hex
            _ => st.dec2hex = false,
        }
    }
}

/// All formats and orders (the green cell matches the expected value).
fn all_formats(ui: &mut egui::Ui, regs: &[u16], st: &DecodeSettings) {
    ui.add_space(4.0);
    ui.collapsing(tr("Tous les formats et ordres (la case verte correspond à la valeur attendue)", "All formats and orders (the green cell matches the expected value)"), |ui| {
        egui::Grid::new("dec_all").striped(true).show(ui, |ui| {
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
                            let shown = v.as_f64().map(|x| regbee::conv::scaled_num(x, st.scale, st.offset)).unwrap_or_else(|| v.to_string());
                            let t = RichText::new(shown).monospace();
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
        self.poll();
        if let Some(id) = self.refresh_after_write.take() {
            if !self.live.as_ref().is_some_and(|l| !l.once) {
                self.start_live(&ctx, id, true);
            }
        }
        self.handle_shortcuts(&ctx);
        self.apply_theme(&ctx);
        egui::Panel::top("menu").show(ui, |ui| {
            aqua::toolbar_bg(ui, true);
            self.menu_ui(ui)
        });
        let pal = style::pal();
        egui::Panel::bottom("status")
            .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(14, 4)))
            .show(ui, |ui| {
                aqua::toolbar_bg(ui, false);
                ui.horizontal(|ui| {
                    ui.spacing_mut().interact_size.y = 18.0;
                    if self.finder.running() || self.ex.running {
                        ui.spinner();
                    }
                    ui.add(egui::Label::new(RichText::new(&self.status).small().color(grey())).truncate());
                });
            });
        // the row panel belongs to the device on screen
        if self.raw_dlg.is_some_and(|(id, _)| Some(id) != self.selected) {
            self.raw_dlg = None;
        }
        let shown = self.page == preview::Page::Device && self.selected.is_some() && (self.side == Some(Side::Link) || (self.side == Some(Side::Row) && self.raw_dlg.is_some()));
        // on a small screen the side panel takes the place of the device list, not of the table
        let width = ui.available_width();
        let room = width >= 1160.0 || !shown;
        if self.side_open && room {
            egui::Panel::left("devices")
                .default_size(222.0)
                .size_range(190.0..=380.0)
                .frame(egui::Frame::new().fill(pal.head).inner_margin(egui::Margin::symmetric(10, 10)))
                .show(ui, |ui| self.list_ui(ui, &ctx));
        }
        if self.journal_open {
            egui::Panel::bottom("journal").resizable(true).default_size(190.0).show(ui, |ui| self.journal_ui(ui));
        }
        if shown {
            egui::Panel::right("side")
                .default_size(380.0)
                .size_range(330.0..=(width - if self.side_open && room { 780.0 } else { 580.0 }).clamp(330.0, 620.0))
                .frame(egui::Frame::new().fill(pal.bg).inner_margin(egui::Margin { left: 14, right: 6, top: 10, bottom: 6 }))
                .show(ui, |ui| self.side_ui(ui));
        }
        if !shown || self.side != Some(Side::Row) {
            // nothing shows the extra registers any more: stop reading them
            self.sync_peek(&ctx, None);
        }
        egui::CentralPanel::default().frame(egui::Frame::new().fill(pal.bg).inner_margin(egui::Margin::symmetric(12, 10))).show(ui, |ui| match self.page {
            preview::Page::Device => self.device_ui(ui, &ctx),
            page => preview::show(ui, page, &mut self.preview, self.prefs.lang),
        });
        self.dialogs(&ctx);
        self.help_windows(&ctx);
        self.maybe_save(&ctx);
    }
}

/// macOS can merge an app's new windows as tabs of the main window ("Prefer tabs: Always",
/// full screen): Regbee windows must stay separate windows that can be moved anywhere.
#[cfg(target_os = "macos")]
fn no_window_tabs() {
    // SAFETY: AppKit class method with no side effect besides this setting, called on the
    // main thread before any window is created.
    unsafe {
        let _: () = objc2::msg_send![objc2::class!(NSWindow), setAllowsAutomaticWindowTabbing: false];
    }
}

fn main() -> eframe::Result<()> {
    #[cfg(target_os = "macos")]
    no_window_tabs();
    // A first argument starting with '-' is not a host (macOS can pass -psn_… when started from the Finder).
    let start_host = std::env::args().nth(1).filter(|a| !a.starts_with('-'));
    let prefs = Prefs::load();
    // app_id: Linux desktops match the window with regbee.desktop (name and icon in the dock)
    let mut viewport = egui::ViewportBuilder::default().with_inner_size([1280.0, 760.0]).with_min_inner_size([960.0, 560.0]).with_title("Regbee").with_app_id("regbee");
    // The icon is also set in the Dock at run time on macOS: same rounded square as the app bundle.
    #[cfg(target_os = "macos")]
    let png = include_bytes!("../../assets/icon/regbee-macos-512.png");
    #[cfg(not(target_os = "macos"))]
    let png = include_bytes!("../../assets/icon/regbee-256.png");
    if let Ok(icon) = eframe::icon_data::from_png_bytes(png) {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    eframe::run_native(
        "Regbee",
        options,
        Box::new(move |cc| {
            style::install(&cc.egui_ctx);
            let mut app = App::new(start_host, prefs);
            app.apply_theme(&cc.egui_ctx);
            Ok(Box::new(app))
        }),
    )
}
