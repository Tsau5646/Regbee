//! "Find devices" window: where to look (network or serial port), time estimate, optional read of
//! each found device's table, then the choice of what to add.
//! Read-only: nothing is written to the devices.

use super::aqua::{self, AquaUi, Gel};
use super::style;
use eframe::egui::{self, pos2, vec2, Align, CornerRadius, Layout, Rect, RichText, Sense, Stroke, StrokeKind, Ui};
use regbee::prefs::{colon, tr};
use regbee::probe::{ProbeControl, Zone};
use regbee::project::Conn;
use regbee::scan::*;
use regbee::transport::{Framing, ParityArg};
use regbee::verify::Check;
use regbee::decode::{ByteOrder, DataFormat};
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Speeds offered.
pub const BAUDS: [u32; 8] = [1200, 2400, 4800, 9600, 19200, 38400, 57600, 115200];
const PARITIES: [ParityArg; 3] = [ParityArg::None, ParityArg::Even, ParityArg::Odd];
/// Zones readable at the end of the scan: (zone, table key, title).
const ZONES: [(Zone, &str, &str); 4] = [
    (Zone::HoldingRegisters, "holding", "Holding Registers"),
    (Zone::InputRegisters, "input", "Input Registers"),
    (Zone::Coils, "coil", "Coils"),
    (Zone::DiscreteInputs, "discrete", "Discrete Inputs"),
];
const SERIAL_TIMEOUT: Duration = Duration::from_millis(200);
const TCP_TIMEOUT: Duration = Duration::from_millis(500);
const TCP_THREADS: usize = 64;
/// Above this, the non-zero registers are not ticked for the table by default.
const MANY_ROWS: usize = 200;

enum FMsg {
    Reading(String),
    Found(Found, Option<Vec<ZoneMap>>),
    Done { failed: Vec<(String, String)>, stopped: bool },
}

/// A device found.
pub struct Hit {
    pub found: Found,
    pub conn: Conn,
    pub table: Option<Vec<ZoneMap>>,
    pub selected: bool,
    /// Also add the non-zero registers read to the table.
    pub add_rows: bool,
    /// Already in the device list (or added from this window).
    pub exists: bool,
    /// Added from this window.
    pub added: bool,
}

impl Hit {
    fn rows(&self) -> Vec<Check> {
        let Some(t) = &self.table else { return Vec::new() };
        let mut out = Vec::new();
        for m in t {
            let (key, title) = ZONES.iter().find(|(z, _, _)| *z == m.zone).map(|(_, k, t)| (*k, *t)).unwrap_or(("holding", "Holding"));
            let short = title.split(' ').next().unwrap_or(title);
            for (&a, &v) in &m.values {
                if v != 0 {
                    out.push(Check {
                        name: format!("{short} {a}"),
                        zone: key.into(),
                        address: a,
                        format: DataFormat::U16,
                        order: ByteOrder::Abcd,
                        count: None,
                        scale: 1.0,
                        offset: 0.0,
                        group: String::new(),
                        addr_style: Default::default(),
                        unit: String::new(),
                        bits: false,
                        bit: None,
                    });
                }
            }
        }
        out
    }

    fn nonzero(&self) -> usize {
        self.table.as_ref().map(|t| t.iter().map(|m| m.nonzero()).sum()).unwrap_or(0)
    }
}

pub struct FinderState {
    pub serial: bool,
    // network
    pub range: String,
    pub framing: Framing,
    pub tcp_port: u16,
    pub tcp_units: String,
    // serial
    pub port: String,
    pub all_ports: bool,
    pub bauds: [bool; 8],
    pub parities: [bool; 3],
    pub stops: [bool; 2],
    pub units: String,
    // table
    pub read_table: bool,
    pub zones: [(bool, String); 4],
    // run
    ctl: Option<Arc<ProbeControl>>,
    table_ctl: Option<Arc<ProbeControl>>,
    rx: Option<Receiver<FMsg>>,
    started: Option<Instant>,
    elapsed: f64,
    estimate: f64,
    reading: String,
    outcome: Option<String>,
    error: Option<String>,
    added: usize,
    pub hits: Vec<Hit>,
    /// Number of hosts in the range (recomputed only when the text changes).
    hosts_cache: (String, Result<usize, String>),
}

impl Default for FinderState {
    fn default() -> Self {
        Self {
            serial: false,
            range: "192.168.1.0/24".into(),
            framing: Framing::Tcp,
            tcp_port: 502,
            tcp_units: "1".into(),
            port: String::new(),
            all_ports: false,
            bauds: [false, false, false, true, true, false, false, false],
            parities: [true, true, false],
            stops: [true, false],
            units: "1-20".into(),
            read_table: true,
            zones: [(true, "0-100".into()), (true, "0-100".into()), (false, "0-100".into()), (false, "0-100".into())],
            ctl: None,
            table_ctl: None,
            rx: None,
            started: None,
            elapsed: 0.0,
            estimate: 0.0,
            reading: String::new(),
            outcome: None,
            error: None,
            added: 0,
            hits: Vec::new(),
            hosts_cache: (String::new(), Err(String::new())),
        }
    }
}

pub enum Action {
    None,
    RefreshPorts,
    /// Devices to add, with the table rows to create.
    Add(Vec<(Found, Vec<Check>)>),
}

/// What the window needs to know from the app.
pub struct Env<'a> {
    pub ports: &'a [String],
    pub labels: &'a HashMap<String, String>,
    pub exists: &'a dyn Fn(&Conn) -> bool,
}

impl FinderState {
    pub fn running(&self) -> bool {
        self.rx.is_some()
    }

    pub fn stop(&self) {
        for c in [&self.ctl, &self.table_ctl].into_iter().flatten() {
            c.cancel.store(true, Ordering::Relaxed);
        }
    }

    fn host_count(&mut self) -> Result<usize, String> {
        if self.hosts_cache.0 != self.range {
            self.hosts_cache = (self.range.clone(), parse_hosts(&self.range).map(|h| h.len()).map_err(|e| e.to_string()));
        }
        self.hosts_cache.1.clone()
    }

    fn sel_bauds(&self) -> Vec<u32> {
        BAUDS.iter().zip(self.bauds).filter(|(_, s)| *s).map(|(b, _)| *b).collect()
    }

    fn sel_parities(&self) -> Vec<ParityArg> {
        PARITIES.iter().zip(self.parities).filter(|(_, s)| *s).map(|(p, _)| *p).collect()
    }

    fn sel_stops(&self) -> Vec<u8> {
        [1u8, 2].iter().zip(self.stops).filter(|(_, s)| *s).map(|(b, _)| *b).collect()
    }

    /// Table ranges asked; a readable error if an entry is invalid.
    fn table_zones(&self) -> Result<Vec<(Zone, Vec<(u16, u16)>)>, String> {
        if !self.read_table {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for (i, (on, text)) in self.zones.iter().enumerate() {
            if *on {
                let r = parse_ranges(text).map_err(|e| format!("{}{} {e}", ZONES[i].2, colon()))?;
                out.push((ZONES[i].0, r));
            }
        }
        Ok(out)
    }

    /// Number of attempts and worst-case duration, or what is missing to start.
    fn plan(&mut self) -> Result<(usize, f64, String), String> {
        if self.serial {
            let units = parse_u8_list(&self.units).map_err(|e| format!("{} {e}", tr("adresses esclaves :", "slave addresses:")))?;
            let (b, p, s) = (self.sel_bauds(), self.sel_parities(), self.sel_stops());
            if self.port.is_empty() {
                return Err(tr("choisis un port série", "choose a serial port").into());
            }
            if b.is_empty() || p.is_empty() || s.is_empty() {
                return Err(tr("coche au moins une vitesse, une parité et un nombre de bits d'arrêt", "tick at least one speed, one parity and one stop-bit setting").into());
            }
            let n = b.len() * p.len() * s.len() * units.len();
            let secs = estimate_serial_secs(&b, p.len() * s.len(), units.len(), SERIAL_TIMEOUT);
            let mut detail = format!("{} {} × {} {}", b.len(), tr("vitesse(s)", "speed(s)"), p.len(), tr("parité(s)", "parity(ies)"));
            if s.len() > 1 {
                detail += &format!(" × {} {}", s.len(), tr("bits d'arrêt", "stop bits"));
            }
            detail += &format!(" × {} {}.", units.len(), tr("adresse(s) esclave", "slave address(es)"));
            let all = estimate_serial_secs(&BAUDS, PARITIES.len(), 247, SERIAL_TIMEOUT);
            detail += &format!(" {} ({} {} × 3 {} × 247 {}) {} {}.", tr("Tout scanner", "Scanning everything"), BAUDS.len(), tr("vitesses", "speeds"), tr("parités", "parities"), tr("adresses", "addresses"), tr("prendrait", "would take"), fmt_duration(all));
            Ok((n, secs, detail))
        } else {
            let hosts = self.host_count().map_err(|e| format!("{} {e}", tr("plage IP :", "IP range:")))?;
            let units = parse_u8_list(&self.tcp_units).map_err(|e| format!("{} {e}", tr("adresses esclaves :", "slave addresses:")))?;
            let n = hosts * units.len();
            let secs = estimate_tcp_secs(hosts, TCP_THREADS, TCP_TIMEOUT);
            let detail = format!(
                "{} {} × {} {}. {}",
                hosts,
                tr("adresse(s) IP", "IP address(es)"),
                units.len(),
                tr("adresse(s) esclave", "slave address(es)"),
                tr("Les adresses sans appareil sont écartées dès le premier essai de connexion.", "Addresses with no device are dropped at the first connection attempt.")
            );
            Ok((n, secs, detail))
        }
    }

    fn start(&mut self, ctx: &egui::Context, env: &Env) {
        self.error = None;
        let zones = match self.table_zones() {
            Ok(z) => z,
            Err(e) => {
                self.error = Some(e);
                return;
            }
        };
        let (_, secs, _) = match self.plan() {
            Ok(p) => p,
            Err(e) => {
                self.error = Some(e);
                return;
            }
        };
        let ctl = Arc::new(ProbeControl::default());
        let tctl = Arc::new(ProbeControl::default());
        let (tx, rx) = channel();
        self.ctl = Some(ctl.clone());
        self.table_ctl = Some(tctl.clone());
        self.rx = Some(rx);
        self.started = Some(Instant::now());
        self.estimate = secs;
        self.elapsed = 0.0;
        self.outcome = None;
        self.reading.clear();
        self.added = 0;
        // keep the devices ticked in a previous scan that were not added yet
        self.hits.retain(|h| h.selected && !h.exists);
        let labels = env.labels.clone();
        let ctx = ctx.clone();
        let serial = self.serial;
        let (port, bauds, parities, stops, units) = (self.port.clone(), self.sel_bauds(), self.sel_parities(), self.sel_stops(), self.units.clone());
        let (range, framing, tcp_port, tcp_units) = (self.range.clone(), self.framing, self.tcp_port, self.tcp_units.clone());
        std::thread::spawn(move || {
            let on_found = |f: &Found, c: &mut regbee::protocol::Client| {
                let table = (!zones.is_empty()).then(|| {
                    let who = labels.get(f.target.split(" @ ").next().unwrap_or("")).cloned().unwrap_or_else(|| f.target.clone());
                    let _ = tx.send(FMsg::Reading(format!("{} {} ({who})…", tr("lecture de la table de l'esclave", "reading the table of slave"), f.unit)));
                    ctx.request_repaint();
                    read_table(c, &zones, Duration::ZERO, Some(tctl.clone()))
                });
                let _ = tx.send(FMsg::Found(f.clone(), table));
                ctx.request_repaint();
            };
            let failed = if serial {
                match parse_u8_list(&units) {
                    Ok(u) => {
                        let opt = SerialScanOptions { bauds, parities, stop_bits: stops, units: u, timeout: SERIAL_TIMEOUT };
                        scan_serial_ctl(vec![port], &opt, Some(&ctl), &on_found).1
                    }
                    Err(e) => vec![(String::new(), e.to_string())],
                }
            } else {
                match (parse_hosts(&range), parse_u8_list(&tcp_units)) {
                    (Ok(h), Ok(u)) => {
                        let opt = TcpScanOptions { port: tcp_port, units: u, framing, timeout: TCP_TIMEOUT, threads: TCP_THREADS };
                        scan_tcp_ctl(h, &opt, Some(&ctl), &on_found);
                        Vec::new()
                    }
                    (Err(e), _) | (_, Err(e)) => vec![(String::new(), e.to_string())],
                }
            };
            let _ = tx.send(FMsg::Done { failed, stopped: ctl.cancel.load(Ordering::Relaxed) });
            ctx.request_repaint();
        });
    }

    /// Collects the messages from the scan thread.
    fn poll(&mut self, env: &Env) {
        let Some(rx) = &self.rx else { return };
        let mut done = None;
        while let Ok(m) = rx.try_recv() {
            match m {
                FMsg::Reading(s) => self.reading = s,
                FMsg::Found(f, table) => {
                    let conn = Conn::from_found(&f);
                    if self.hits.iter().any(|h| h.conn.same_target(&conn)) {
                        continue;
                    }
                    let exists = (env.exists)(&conn);
                    let n: usize = table.as_ref().map(|t| t.iter().map(|m| m.nonzero()).sum()).unwrap_or(0);
                    self.hits.push(Hit { found: f, conn, table, selected: !exists, add_rows: n > 0 && n <= MANY_ROWS, exists, added: false });
                    self.reading.clear();
                }
                FMsg::Done { failed, stopped } => done = Some((failed, stopped)),
            }
        }
        if let Some((failed, stopped)) = done {
            self.rx = None;
            self.elapsed = self.started.map(|t| t.elapsed().as_secs_f64()).unwrap_or(0.0);
            self.reading.clear();
            let n = self.hits.len();
            let mut msg = if stopped { tr("Scan arrêté", "Scan stopped").to_string() } else { tr("Scan terminé", "Scan finished").to_string() };
            msg += &format!(" {} {}{} {n} {}.", tr("en", "in"), fmt_duration(self.elapsed), colon(), tr("appareil(s) trouvé(s)", "device(s) found"));
            if let Some((p, e)) = failed.first() {
                self.error = Some(if p.is_empty() { e.clone() } else { format!("{} {p}{} {e} ({})", tr("Impossible d'ouvrir", "Cannot open"), colon(), tr("port occupé par un autre logiciel, ou droits insuffisants", "port used by another program, or insufficient rights")) });
            }
            self.outcome = Some(msg);
        }
    }
}

/// "21 s", "3 min 05 s", "1 h 02 min".
pub fn fmt_duration(s: f64) -> String {
    let s = s.round().max(0.0) as u64;
    if s < 60 {
        format!("{s} s")
    } else if s < 3600 {
        format!("{} min {:02} s", s / 60, s % 60)
    } else {
        format!("{} h {:02} min", s / 3600, (s % 3600) / 60)
    }
}

// ---------------------------------------------------------------- small building blocks

fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let p = style::pal();
    egui::Frame::new()
        .fill(p.surface)
        .stroke(Stroke::new(1.0, p.line))
        .corner_radius(10)
        .inner_margin(egui::Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

fn title(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).family(style::semibold()).size(14.0));
}

fn field_label(ui: &mut Ui, text: &str) {
    ui.add_space(4.0);
    ui.label(RichText::new(text).family(style::semibold()).size(12.5).color(style::pal().mute));
}

/// Mode card (Network / Serial port).
fn mode_card(ui: &mut Ui, selected: bool, head: &str, sub: &str, width: f32) -> bool {
    let p = style::pal();
    let (fill, stroke) = if selected { (p.accent.gamma_multiply(if p.dark { 0.25 } else { 0.08 }), Stroke::new(2.0, p.accent)) } else { (p.surface, Stroke::new(1.0, p.line)) };
    let r = egui::Frame::new()
        .fill(fill)
        .stroke(stroke)
        .corner_radius(10)
        .inner_margin(egui::Margin::symmetric(12, 9))
        .show(ui, |ui| {
            ui.set_width(width - 24.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(RichText::new(head).family(style::semibold()).size(13.5).color(if selected { p.accent } else { p.ink }));
                ui.label(RichText::new(sub).size(11.5).color(p.mute));
            });
        });
    let resp = ui.interact(r.response.rect, egui::Id::unique(("finder_mode", head)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    resp.clicked()
}

/// Toggle chip (speeds, parities…).
fn chip(ui: &mut Ui, on: &mut bool, text: &str) -> egui::Response {
    let p = style::pal();
    let label = if *on { format!("✓ {text}") } else { text.to_string() };
    let font = egui::FontId::proportional(13.0);
    let galley = ui.painter().layout_no_wrap(label, font, if *on { p.accent } else { p.ink });
    let size = vec2(galley.size().x + 22.0, 28.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let (fill, stroke) = if *on {
            (p.accent.gamma_multiply(if p.dark { 0.28 } else { 0.10 }), Stroke::new(1.4, p.accent))
        } else if resp.hovered() {
            (p.sel, Stroke::new(1.0, p.field_line))
        } else {
            (p.surface, Stroke::new(1.0, p.field_line))
        };
        ui.painter().rect(rect, CornerRadius::same(14), fill, stroke, StrokeKind::Inside);
        let at = rect.center() - galley.size() / 2.0;
        ui.painter().galley(at, galley, p.ink);
    }
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if resp.clicked() {
        *on = !*on;
    }
    resp
}

/// Address map of a zone: track over the asked ranges, light green = readable, green = non-zero
/// value.
fn zone_map(ui: &mut Ui, m: &ZoneMap) {
    let p = style::pal();
    let w = ui.available_width().min(520.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 10.0), Sense::hover());
    let total: u32 = m.asked.iter().map(|(a, b)| (*b - *a) as u32 + 1).sum();
    if total == 0 || !ui.is_rect_visible(rect) {
        return;
    }
    let gap = 3.0;
    let usable = (w - gap * (m.asked.len().saturating_sub(1)) as f32).max(10.0);
    let painter = ui.painter();
    let mut x = rect.left();
    for &(a, b) in &m.asked {
        let span = (b - a) as u32 + 1;
        let seg_w = usable * span as f32 / total as f32;
        let seg = Rect::from_min_size(pos2(x, rect.top()), vec2(seg_w.max(2.0), rect.height()));
        painter.rect(seg, CornerRadius::same(3), p.stripe, Stroke::new(1.0, p.field_line), StrokeKind::Inside);
        for (&addr, &v) in m.values.range(a..=b) {
            let x0 = seg.left() + seg_w * (addr - a) as f32 / span as f32;
            let cw = (seg_w / span as f32).max(1.5);
            let c = if v != 0 { p.ok } else { p.ok.gamma_multiply(0.35) };
            painter.rect_filled(Rect::from_min_size(pos2(x0, seg.top() + 1.0), vec2(cw, seg.height() - 2.0)), CornerRadius::ZERO, c);
        }
        x += seg_w + gap;
    }
    let asked = m.asked.iter().map(|(a, b)| if a == b { a.to_string() } else { format!("{a}-{b}") }).collect::<Vec<_>>().join(", ");
    resp.on_hover_text(format!("{} {asked}\n{}", tr("Plages lues :", "Ranges read:"), tr("vert clair : lisible (0) · vert : valeur non nulle", "light green: readable (0) · green: non-zero value")));
}

// ---------------------------------------------------------------- window

pub fn window(ctx: &egui::Context, open: &mut bool, st: &mut FinderState, env: &Env) -> Action {
    st.poll(env);
    // useful ports first: named adapters, without Bluetooth / consoles / the Mac's tty duplicates
    let ports: Vec<String> = {
        let mut v: Vec<String> = env.ports.iter().filter(|p| st.all_ports || !is_noise_port(p, env.ports)).cloned().collect();
        v.sort_by_key(|p| !env.labels.contains_key(p));
        v
    };
    if !ports.contains(&st.port) {
        st.port = ports.first().cloned().unwrap_or_default();
    }
    let mut action = Action::None;
    let mut close = false;
    super::OsWindow::new(tr("Chercher des appareils", "Find devices"))
        .id_salt("finder")
        .open(open)
        .default_size([1060.0, 760.0])
        .scroll(false)
        .show(ctx, |ui| {
            let p = style::pal();
            ui.label(RichText::new(tr("Chercher des appareils", "Find devices")).family(style::semibold()).size(19.0));
            ui.label(RichText::new(tr("Lecture seule : le scan n'écrit rien dans les appareils. Plus tu cibles, plus c'est rapide.", "Read-only: the scan writes nothing to the devices. The narrower the search, the faster it is.")).color(p.mute));
            ui.add_space(6.0);

            // ---------------------------------------------------------------- footer
            egui::Panel::bottom("finder_foot").frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(0, 10))).show(ui, |ui| {
                ui.horizontal(|ui| {
                    if ui.gel(tr("Fermer", "Close")).clicked() {
                        close = true;
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let chosen: Vec<&Hit> = st.hits.iter().filter(|h| h.selected && !h.exists).collect();
                        let n = chosen.len();
                        let rows: usize = chosen.iter().filter(|h| h.add_rows).map(|h| h.nonzero()).sum();
                        if ui.add_enabled(n > 0, Gel::new(format!("{} ({n})", tr("Ajouter la sélection", "Add the selection"))).primary()).clicked() {
                            let mut add = Vec::new();
                            for h in st.hits.iter_mut().filter(|h| h.selected && !h.exists) {
                                add.push((h.found.clone(), if h.add_rows { h.rows() } else { Vec::new() }));
                                h.exists = true;
                                h.added = true;
                                h.selected = false;
                            }
                            st.added += add.len();
                            action = Action::Add(add);
                        }
                        let note = if n > 0 {
                            let mut s = format!("{n} {}", tr("appareil(s) à ajouter", "device(s) to add"));
                            if rows > 0 {
                                s += &format!(", {rows} {}", tr("ligne(s) de table", "table row(s)"));
                            }
                            s
                        } else if st.added > 0 {
                            format!("{} {}", st.added, tr("appareil(s) ajouté(s) à la liste.", "device(s) added to the list."))
                        } else {
                            tr("Aucun appareil à ajouter pour l'instant.", "No device to add yet.").to_string()
                        };
                        ui.label(RichText::new(note).color(p.mute));
                    });
                });
            });

            // ---------------------------------------------------------------- two columns
            let h = ui.available_height();
            let left_w = 470.0_f32.min(ui.available_width() * 0.5);
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(vec2(left_w, h), Layout::top_down(Align::Min), |ui| {
                    egui::ScrollArea::vertical().id_salt("finder_left").auto_shrink([false, false]).show(ui, |ui| {
                        ui.set_width(left_w - 14.0);
                        if let Some(a) = left(ui, st, env, &ports) {
                            action = a;
                        }
                    });
                });
                ui.add_space(12.0);
                ui.allocate_ui_with_layout(vec2(ui.available_width(), h), Layout::top_down(Align::Min), |ui| {
                    egui::ScrollArea::vertical().id_salt("finder_right").auto_shrink([false, false]).show(ui, |ui| {
                        ui.set_width(ui.available_width() - 6.0);
                        right(ui, st, env);
                    });
                });
            });
        });
    if close {
        *open = false;
    }
    if !*open {
        st.stop();
    }
    action
}

fn left(ui: &mut Ui, st: &mut FinderState, env: &Env, ports: &[String]) -> Option<Action> {
    let p = style::pal();
    let mut action = None;
    let busy = st.running();
    let w = (ui.available_width() - 10.0) / 2.0;
    ui.add_enabled_ui(!busy, |ui| {
        ui.horizontal(|ui| {
            if mode_card(ui, !st.serial, tr("Réseau (TCP)", "Network (TCP)"), tr("Plage d'adresses IP, port,\nadresses esclaves.", "IP address range, port,\nslave addresses."), w) {
                st.serial = false;
            }
            if mode_card(ui, st.serial, tr("Port série (RTU)", "Serial port (RTU)"), tr("Vitesses, parités et adresses\nesclaves à essayer.", "Speeds, parities and slave\naddresses to try."), w) {
                st.serial = true;
            }
        });
        ui.add_space(10.0);

        // ---------------------------------------------------------------- 1 · where to look
        card(ui, |ui| {
            title(ui, tr("1 · Où chercher", "1 · Where to look"));
            if st.serial {
                field_label(ui, tr("Port série", "Serial port"));
                ui.horizontal(|ui| {
                    let name = |q: &str| env.labels.get(q).cloned().unwrap_or_else(|| q.to_string());
                    let shown = if st.port.is_empty() { tr("aucun port détecté", "no port detected").to_string() } else { name(&st.port) };
                    egui::ComboBox::from_id_salt("finder_port").width(ui.available_width() - 40.0).selected_text(shown).show_ui(ui, |ui| {
                        for q in ports {
                            let text = match env.labels.get(q) {
                                Some(n) => format!("{n}   {q}"),
                                None => q.clone(),
                            };
                            ui.choice_value(&mut st.port, q.clone(), text);
                        }
                    });
                    if ui.gel_small("↻").on_hover_text(tr("Actualiser la liste des ports", "Refresh the port list")).clicked() {
                        action = Some(Action::RefreshPorts);
                    }
                });
                ui.horizontal(|ui| {
                    if !st.port.is_empty() && env.labels.contains_key(&st.port) {
                        ui.label(RichText::new(&st.port).small().monospace().color(p.mute));
                    }
                    let hidden = env.ports.len() - env.ports.iter().filter(|q| !is_noise_port(q, env.ports)).count();
                    if hidden > 0 || st.all_ports {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.gel_check(&mut st.all_ports, RichText::new(format!("{} ({hidden} {})", tr("tous les ports", "all ports"), tr("masqués", "hidden"))).small())
                                .on_hover_text(tr("Bluetooth, consoles de débogage et doublons /dev/tty.* (sur Mac, on ouvre /dev/cu.*) sont masqués.", "Bluetooth, debug consoles and /dev/tty.* duplicates (on a Mac, /dev/cu.* is the one to open) are hidden."));
                        });
                    }
                });
                if ports.is_empty() {
                    ui.label(RichText::new(tr("Aucun port série détecté : branche l'adaptateur (pilote installé), puis ↻.", "No serial port detected: plug in the adapter (driver installed), then ↻.")).color(p.bad));
                }
                field_label(ui, tr("Vitesses à essayer", "Speeds to try"));
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                    for (i, b) in BAUDS.iter().enumerate() {
                        chip(ui, &mut st.bauds[i], &b.to_string());
                    }
                });
                field_label(ui, tr("Parités à essayer", "Parities to try"));
                let fmt = |c: char| -> String {
                    let s: Vec<String> = [1u8, 2].iter().zip(st.stops).filter(|(_, on)| *on).map(|(b, _)| format!("8{c}{b}")).collect();
                    if s.is_empty() { format!("8{c}") } else { s.join("/") }
                };
                let names = [format!("{} ({})", tr("Aucune", "None"), fmt('N')), format!("{} ({})", tr("Paire", "Even"), fmt('E')), format!("{} ({})", tr("Impaire", "Odd"), fmt('O'))];
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                    for (i, n) in names.iter().enumerate() {
                        chip(ui, &mut st.parities[i], n);
                    }
                });
                field_label(ui, tr("Bits d'arrêt", "Stop bits"));
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                    chip(ui, &mut st.stops[0], "1");
                    chip(ui, &mut st.stops[1], "2");
                    ui.label(RichText::new(tr("2 bits d'arrêt : surtout sans parité (8N2)", "2 stop bits: mostly without parity (8N2)")).small().color(p.mute));
                });
                field_label(ui, tr("Adresses esclaves", "Slave addresses"));
                ui.add(egui::TextEdit::singleline(&mut st.units).align(egui::Align2::LEFT_CENTER).desired_width(200.0).font(egui::TextStyle::Monospace));
                ui.label(RichText::new(tr("ex. 1-20 ou 1, 15, 30-35", "e.g. 1-20 or 1, 15, 30-35")).small().color(p.mute));
            } else {
                field_label(ui, tr("Plage d'adresses IP", "IP address range"));
                ui.add(egui::TextEdit::singleline(&mut st.range).align(egui::Align2::LEFT_CENTER).desired_width(f32::INFINITY).font(egui::TextStyle::Monospace).hint_text("192.168.1.0/24"));
                ui.label(RichText::new(tr("ex. 192.168.1.0/24 ou 192.168.1.10-192.168.1.50", "e.g. 192.168.1.0/24 or 192.168.1.10-192.168.1.50")).small().color(p.mute));
                field_label(ui, tr("Protocole", "Protocol"));
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                    let mut tcp = st.framing == Framing::Tcp;
                    let mut gw = !tcp;
                    if chip(ui, &mut tcp, "Modbus TCP").clicked() {
                        st.framing = Framing::Tcp;
                    }
                    if chip(ui, &mut gw, tr("RTU sur TCP (passerelle)", "RTU over TCP (gateway)")).clicked() {
                        st.framing = Framing::RtuOverTcp;
                    }
                });
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        field_label(ui, tr("Port", "Port"));
                        ui.add(egui::DragValue::new(&mut st.tcp_port).range(1..=65535));
                    });
                    ui.add_space(20.0);
                    ui.vertical(|ui| {
                        field_label(ui, tr("Adresses esclaves", "Slave addresses"));
                        ui.add(egui::TextEdit::singleline(&mut st.tcp_units).align(egui::Align2::LEFT_CENTER).desired_width(150.0).font(egui::TextStyle::Monospace));
                    });
                });
                ui.label(RichText::new(tr("Un automate répond en général à l'adresse 1 (ou 255) ; une passerelle RS-485 relaie vers 1 à 247.", "A PLC usually answers at address 1 (or 255); an RS-485 gateway relays to 1 to 247.")).small().color(p.mute));
            }

            // estimate
            ui.add_space(8.0);
            match st.plan() {
                Ok((n, secs, detail)) => {
                    let col = if secs < 60.0 { p.ok } else if secs < 600.0 { p.warn } else { p.bad };
                    egui::Frame::new().fill(col.gamma_multiply(if p.dark { 0.18 } else { 0.08 })).corner_radius(8).inner_margin(egui::Margin::same(10)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let prefix = if st.serial { "" } else { tr("au plus ", "at most ") };
                        ui.label(RichText::new(format!("≈ {n} {} · {prefix}{} {}", tr("tentatives", "attempts"), tr("environ", "about"), fmt_duration(secs))).family(style::semibold()).color(col));
                        ui.label(RichText::new(detail).small().color(p.mute));
                        if st.read_table {
                            ui.label(RichText::new(tr("+ lecture de la table de chaque appareil trouvé.", "+ reading the table of each device found.")).small().color(p.mute));
                        }
                    });
                }
                Err(e) => {
                    style::status_text(ui, "✘", p.bad, e, false);
                }
            }
        });
        ui.add_space(10.0);

        // ---------------------------------------------------------------- 2 · table
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.gel_check(&mut st.read_table, "");
                title(ui, tr("2 · Lire aussi la table de chaque appareil trouvé", "2 · Also read the table of each device found"));
            });
            ui.label(
                RichText::new(tr(
                    "Un appareil peut avoir 65 536 adresses par zone : indique seulement les plages utiles (ex. 0-100, 3000-3200). Hexa accepté : 0x0BB8-0x0C80.",
                    "A device can have 65,536 addresses per zone: give only the useful ranges (e.g. 0-100, 3000-3200). Hex accepted: 0x0BB8-0x0C80.",
                ))
                .small()
                .color(p.mute),
            );
            ui.add_space(4.0);
            ui.add_enabled_ui(st.read_table, |ui| {
                egui::Grid::new("finder_zones").num_columns(2).spacing([10.0, 8.0]).show(ui, |ui| {
                    for (i, (z, _, t)) in ZONES.iter().enumerate() {
                        let (on, text) = &mut st.zones[i];
                        ui.gel_check(on, RichText::new(format!("{t} (FC{:02})", z.fc())).family(style::semibold()));
                        let bad = *on && parse_ranges(text).is_err();
                        ui.add_enabled(*on, egui::TextEdit::singleline(text).align(egui::Align2::LEFT_CENTER).desired_width(f32::INFINITY).font(egui::TextStyle::Monospace).text_color_opt(bad.then_some(p.bad)));
                        ui.end_row();
                    }
                });
                ui.label(RichText::new(tr("Les registres non nuls lus pourront être ajoutés à la table de l'appareil.", "Non-zero registers read can be added to the device table.")).small().color(p.mute));
            });
        });
    });
    action
}

fn right(ui: &mut Ui, st: &mut FinderState, env: &Env) {
    let p = style::pal();
    let busy = st.running();
    card(ui, |ui| {
        ui.horizontal(|ui| {
            let head = if busy {
                tr("Scan en cours…", "Scan running…")
            } else if st.outcome.is_some() {
                tr("Scan terminé", "Scan finished")
            } else {
                tr("Prêt à lancer", "Ready to start")
            };
            title(ui, head);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let est = if busy { st.estimate } else { st.plan().map(|x| x.1).unwrap_or(0.0) };
                let txt = if busy {
                    let el = st.started.map(|t| t.elapsed().as_secs_f64()).unwrap_or(0.0);
                    format!("{} {} / ≈ {}", fmt_duration(el), tr("écoulées", "elapsed"), fmt_duration(est))
                } else if est > 0.0 {
                    format!("{} ≈ {}", tr("durée estimée", "estimated time"), fmt_duration(est))
                } else {
                    String::new()
                };
                ui.label(RichText::new(txt).small().color(p.mute));
            });
        });
        ui.add_space(6.0);
        let frac = st.ctl.as_ref().map(|c| c.fraction()).unwrap_or(if st.outcome.is_some() { 1.0 } else { 0.0 });
        aqua::progress(ui, frac, busy, ui.available_width());
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if busy {
                if ui.add(Gel::new(tr("■ Arrêter", "■ Stop")).stop()).on_hover_text(tr("garde les appareils déjà trouvés", "keeps the devices already found")).clicked() {
                    st.stop();
                }
                let found = st.hits.len();
                ui.label(format!("{found} {}", tr("trouvé(s)", "found")));
            } else {
                let label = if st.outcome.is_some() { tr("▶ Relancer le scan", "▶ Run the scan again") } else { tr("▶ Lancer le scan", "▶ Start the scan") };
                if ui.add_enabled(st.plan().is_ok(), Gel::new(label).primary()).clicked() {
                    st.start(ui.ctx(), env);
                }
            }
        });
        if busy && !st.reading.is_empty() {
            ui.label(RichText::new(&st.reading).small().color(p.mute));
        }
        if let Some(o) = &st.outcome {
            ui.label(RichText::new(o).small().color(p.mute));
        }
        if let Some(e) = &st.error {
            style::status_text(ui, "✘", p.bad, e.clone(), false);
        }
    });
    ui.add_space(10.0);

    if st.hits.is_empty() {
        let text = if busy {
            tr("Les appareils apparaissent ici au fur et à mesure.", "Devices show up here as they are found.").to_string()
        } else if st.outcome.is_some() {
            if st.serial {
                tr(
                    "Aucun appareil n'a répondu. Vérifie : les fils A/B (inverse-les si besoin), la masse commune, la résistance de fin de ligne, puis élargis les vitesses, parités et adresses.",
                    "No device answered. Check: the A/B wires (swap them if needed), the common ground, the line termination, then widen the speeds, parities and addresses.",
                )
                .to_string()
            } else {
                let mut t = tr(
                    "Aucun appareil n'a répondu. Vérifie que l'ordinateur est sur le même réseau (adresse IP et masque), le port (502 en général) et les adresses esclaves.",
                    "No device answered. Check that the computer is on the same network (IP address and mask), the port (usually 502) and the slave addresses.",
                )
                .to_string();
                // macOS 15+ blocks the local network until the user allows the app.
                if cfg!(target_os = "macos") {
                    t += tr(
                        "\n\nmacOS : Regbee doit être autorisé dans Réglages Système › Confidentialité et sécurité › Réseau local, puis relance le scan.",
                        "\n\nmacOS: Regbee must be allowed in System Settings › Privacy & Security › Local Network, then run the scan again.",
                    );
                }
                t
            }
        } else {
            tr(
                "Règle la zone de recherche à gauche : l'estimation du temps se met à jour en direct. Puis lance le scan. Les appareils apparaissent ici au fur et à mesure, avec la carte des adresses qui répondent.",
                "Set the search area on the left: the time estimate updates live. Then start the scan. Devices show up here as they are found, with the map of the addresses that answer.",
            )
            .to_string()
        };
        egui::Frame::new().stroke(Stroke::new(1.0, p.field_line)).corner_radius(10).inner_margin(egui::Margin::same(16)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(text).color(p.mute));
        });
        return;
    }

    ui.horizontal(|ui| {
        title(ui, &format!("{} ({})", tr("Appareils trouvés", "Devices found"), st.hits.len()));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let selectable: Vec<usize> = st.hits.iter().enumerate().filter(|(_, h)| !h.exists).map(|(i, _)| i).collect();
            if !selectable.is_empty() {
                let all = selectable.iter().all(|&i| st.hits[i].selected);
                if ui.gel_small(if all { tr("Tout décocher", "Untick all") } else { tr("Tout cocher", "Tick all") }).clicked() {
                    for i in selectable {
                        st.hits[i].selected = !all;
                    }
                }
            }
        });
    });
    ui.add_space(4.0);
    for (k, h) in st.hits.iter_mut().enumerate() {
        ui.push_id(("hit", k), |ui| hit_card(ui, h, env));
        ui.add_space(8.0);
    }
}

fn hit_card(ui: &mut Ui, h: &mut Hit, env: &Env) {
    let p = style::pal();
    let fill = if h.selected { p.accent.gamma_multiply(if p.dark { 0.18 } else { 0.05 }) } else { p.surface };
    let stroke = if h.selected { Stroke::new(1.5, p.accent) } else { Stroke::new(1.0, p.line) };
    egui::Frame::new().fill(fill).stroke(stroke).corner_radius(10).inner_margin(egui::Margin::same(12)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let ident = h.found.device_id.as_ref().map(|v| v.iter().map(|o| o.value.clone()).collect::<Vec<_>>().join(" / ")).filter(|s| !s.is_empty());
        let name = ident.unwrap_or_else(|| format!("{} {}", tr("Esclave", "Slave"), h.conn.unit));
        ui.horizontal(|ui| {
            ui.add_enabled_ui(!h.exists, |ui| {
                ui.gel_check(&mut h.selected, RichText::new(&name).family(style::semibold()).size(14.0));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if h.added {
                    aqua::pill(ui, tr("✔ ajouté", "✔ added"), p.ok);
                } else if h.exists {
                    aqua::pill(ui, tr("déjà dans la liste", "already listed"), p.mute);
                } else {
                    aqua::pill(ui, tr("nouveau", "new"), p.ok);
                }
            });
        });
        // where it answers
        let mut where_ = h.conn.label();
        if let Some(n) = env.labels.get(&h.conn.serial).filter(|_| !h.conn.serial.is_empty()) {
            where_ = where_.replacen(&h.conn.serial, n, 1);
        }
        ui.label(RichText::new(where_).small().color(p.mute));
        let resp = &h.found.response;
        let (col, txt) = if resp.starts_with("exception") {
            (p.warn, format!("{} {resp} {}", tr("répond par", "answers with"), tr("(l'appareil est bien là, l'adresse 0 n'est pas lisible)", "(the device is there, address 0 is not readable)")))
        } else {
            (p.ok, format!("{} {resp}", tr("répond :", "answers:")))
        };
        ui.label(RichText::new(txt).small().color(col));

        // address map
        if let Some(t) = &h.table {
            ui.add_space(6.0);
            for m in t {
                let zt = ZONES.iter().find(|(z, _, _)| *z == m.zone).map(|(_, _, t)| *t).unwrap_or("?");
                let line = if m.refused {
                    RichText::new(format!("{zt} (FC{:02}){} {}", m.zone.fc(), colon(), tr("non gérée par l'appareil", "not supported by the device"))).small().color(p.mute)
                } else {
                    RichText::new(format!("{zt} (FC{:02}){} {} {} · {} {}", m.zone.fc(), colon(), m.values.len(), tr("lisible(s)", "readable"), m.nonzero(), tr("non nulle(s)", "non-zero"))).small()
                };
                ui.label(line);
                if !m.refused {
                    zone_map(ui, m);
                }
            }
            let n = h.nonzero();
            if n > 0 && !h.exists {
                ui.add_space(4.0);
                ui.gel_check(&mut h.add_rows, format!("{} {n} {}", tr("Ajouter aussi les", "Also add the"), tr("registre(s) non nul(s) à la table", "non-zero register(s) to the table")));
                if n > MANY_ROWS {
                    ui.label(RichText::new(tr("Beaucoup de lignes : préfère « Scanner la table » de l'appareil, qui permet de trier et de choisir.", "Many rows: prefer the device's “Scan the table”, which lets you sort and choose.")).small().color(p.warn));
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_read_well() {
        assert_eq!(fmt_duration(21.4), "21 s");
        assert_eq!(fmt_duration(926.0), "15 min 26 s");
        assert_eq!(fmt_duration(3720.0), "1 h 02 min");
    }

    #[test]
    fn rows_from_table_only_non_zero() {
        let mut values = std::collections::BTreeMap::new();
        values.insert(3u16, 0u16);
        values.insert(4, 50);
        let f = Found { transport: "tcp".into(), target: "127.0.0.1:502".into(), unit: 1, response: "FC03 @0 = 0".into(), device_id: None };
        let h = Hit { conn: Conn::from_found(&f), found: f, table: Some(vec![ZoneMap { zone: Zone::HoldingRegisters, asked: vec![(0, 10)], values, refused: false }]), selected: true, add_rows: true, exists: false, added: false };
        let r = h.rows();
        assert_eq!(r.len(), 1);
        assert_eq!((r[0].zone.as_str(), r[0].address, r[0].name.as_str()), ("holding", 4, "Holding 4"));
    }
}
