//! "Scan the device table" window: refine options, start / pause / stop with a progress bar,
//! re-reads to compare the values, then the list of found addresses with a confidence clue, where
//! the user ticks what goes into the table.
//!
//! The clue stays a **clue**: a readable address is not necessarily used, a zero or stable value
//! is not necessarily useless. The window shows the reasons instead of deciding.

use super::aqua::{AquaUi, Gel};
use eframe::egui::{self, Color32, RichText};
use regbee::decode::{ByteOrder, DataFormat};
use regbee::prefs::{colon, tr};
use regbee::probe::{ProbeControl, Report, Zone};
use regbee::profile::Profile;
use regbee::recognize::{self, FloatPair, Match};
use regbee::verify::Check;
use std::collections::BTreeMap;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;

/// Zones in reading and listing order: registers first (almost always where the useful values
/// are), then bits. (zone, table key, title)
pub const ZONES: [(Zone, &str, &str); 4] = [
    (Zone::HoldingRegisters, "holding", "Holding"),
    (Zone::InputRegisters, "input", "Input"),
    (Zone::Coils, "coil", "Coil"),
    (Zone::DiscreteInputs, "discrete", "Discrete"),
];

/// Above this share of readable addresses, the whole zone is considered to answer (PLC memory):
/// being readable proves nothing there.
const DENSE: f64 = 0.9;

/// One full read of the found addresses: values per zone.
pub type Pass = Vec<(Zone, BTreeMap<u16, u16>)>;

fn info(zone: Zone) -> (&'static str, &'static str) {
    ZONES.iter().find(|(z, _, _)| *z == zone).map(|(_, k, t)| (*k, *t)).unwrap_or(("holding", "Holding"))
}

fn title_of_key(key: &str) -> &'static str {
    ZONES.iter().find(|(_, k, _)| *k == key).map(|(_, _, t)| *t).unwrap_or("Holding")
}

/// An address found by the scan, with the history of its reads.
pub struct Item {
    pub zone: Zone,
    /// Table key: "holding", "input", "coil", "discrete".
    pub key: &'static str,
    pub title: &'static str,
    /// Wire address (as in the tables).
    pub addr: u16,
    /// Last value read.
    pub value: u16,
    pub min: u16,
    pub max: u16,
    /// Number of successful reads.
    pub samples: u32,
    /// Number of times the value changed from one read to the next.
    pub changes: u32,
    /// The value changed at the last read.
    pub changed_last: bool,
    /// The whole zone (or nearly) answers: being readable is no clue.
    pub dense: bool,
    pub selected: bool,
    /// Already in the device table (same zone, same address).
    pub present: bool,
    /// This address and the next one read like a float.
    pub float: Option<FloatPair>,
}

/// Clue level: 0 weak, 1 possible, 2 likely, 3 strong.
fn level(score: u8) -> u8 {
    score.min(3)
}

impl Item {
    /// Score and reasons, in tooltip order.
    /// +1 readable while the zone refuses other addresses; +1 non-zero value; +2 changing value.
    pub fn clues(&self) -> (u8, Vec<String>) {
        let mut score = 0;
        let mut why = Vec::new();
        if self.dense {
            why.push(tr("○ toute la zone répond : être lisible ne prouve rien ici", "○ the whole zone answers: being readable proves nothing here").to_string());
        } else {
            score += 1;
            why.push(tr("● lisible alors que l'appareil refuse d'autres adresses de la zone : il la déclare", "● readable while the device refuses other addresses of the zone: it declares this one").to_string());
        }
        if self.max != 0 {
            score += 1;
            why.push(tr("● valeur non nulle", "● non-zero value").to_string());
        } else {
            why.push(tr("○ toujours 0 : registre inutilisé, ou simplement à 0 pour l'instant", "○ always 0: unused register, or simply 0 for now").to_string());
        }
        if self.changes > 0 {
            score += 2;
            why.push(format!("●● {} ({} → {}, {} {} / {} {})", tr("valeur qui varie", "changing value"), self.min, self.max, self.changes, tr("changement(s)", "change(s)"), self.samples, tr("lectures", "reads")));
        } else if self.samples > 1 {
            why.push(format!(
                "○ {} {} {}{} {}",
                tr("identique sur", "identical over"),
                self.samples,
                tr("lectures", "reads"),
                colon(),
                tr("constante, mesure stable ou registre inutilisé, impossible à dire", "constant, stable measurement or unused register, impossible to tell")
            ));
        } else {
            why.push(tr("○ une seule lecture : relis pour voir si elle varie", "○ a single read: read again to see whether it changes").to_string());
        }
        if self.present {
            why.push(tr("★ déjà dans la table", "★ already in the table").to_string());
        }
        (score, why)
    }

    /// Same score as `clues`, without building the texts: called for every address on every frame
    /// (filter, sort), it must stay cheap even with tens of thousands of addresses.
    fn score(&self) -> u8 {
        (!self.dense) as u8 + (self.max != 0) as u8 + 2 * (self.changes > 0) as u8
    }

    /// Pre-ticked: it carries a value (non-zero or changing) and is not already in the table.
    fn suggested(&self) -> bool {
        !self.present && (self.max != 0 || self.changes > 0)
    }

    fn add(&mut self, v: u16) {
        self.changed_last = self.samples > 0 && v != self.value;
        if self.changed_last {
            self.changes += 1;
        }
        if self.samples == 0 {
            (self.min, self.max) = (v, v);
        } else {
            self.min = self.min.min(v);
            self.max = self.max.max(v);
        }
        self.value = v;
        self.samples += 1;
    }
}

/// State of the zone at the end of the scan.
pub struct ZoneLine {
    pub title: &'static str,
    pub fc: u8,
    pub status: String,
    pub complete: bool,
    pub readable: usize,
    pub nonzero: usize,
    pub dense: bool,
}

/// What the list shows.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Show {
    /// At least one clue (readable in a sparse zone, non-zero or changing).
    Clues,
    NonZero,
    Varying,
    /// Always 0 and never changed: to check before discarding them.
    QuietZeros,
    All,
}

impl Show {
    fn label(self) -> &'static str {
        match self {
            Show::Clues => tr("Avec au moins un indice", "With at least one clue"),
            Show::NonZero => tr("Non nulles", "Non-zero"),
            Show::Varying => tr("Qui varient", "Changing"),
            Show::QuietZeros => tr("Toujours à 0 (à vérifier)", "Always 0 (to check)"),
            Show::All => tr("Toutes", "All"),
        }
    }
}

pub struct ExploreState {
    // ---- settings (displayed addresses, device numbering base, bounds included)
    pub from: u32,
    pub to: u32,
    pub zones: [bool; 4],
    pub delay_ms: u64,
    /// Fast mode: a refused block of 8 addresses or fewer is not detailed.
    pub fast: bool,
    /// Number of reads (the scan counts as the first one).
    pub reads: u32,
    /// Interval between two reads, in seconds.
    pub interval_s: f64,
    // ---- run
    pub running: bool,
    /// The running task is a re-read (not a scan).
    pub rereading: bool,
    pub control: Option<Arc<ProbeControl>>,
    pub message: String,
    pub started: Option<Instant>,
    pub elapsed_s: f64,
    // ---- result
    pub result_dev: Option<u64>,
    pub lines: Vec<ZoneLine>,
    pub items: Vec<Item>,
    /// Ranges found, to read again.
    pub ranges: Vec<(Zone, Vec<(u16, u16)>)>,
    pub stopped_early: bool,
    /// Failed reads at the last re-read (skipped blocks).
    pub last_failed: u32,
    // ---- list filters
    pub show: Show,
    pub filter_zone: Option<&'static str>,
    pub filter_text: String,
    pub sort_by_clue: bool,
    /// Add the suggested floats as one 32-bit row instead of two 16-bit rows.
    pub use_floats: bool,
    /// Official profiles that fit what answered.
    pub matches: Vec<Match>,
    /// Fold the options on the next frame (a result just arrived: the list needs room).
    pub fold_options: bool,
}

impl Default for ExploreState {
    fn default() -> Self {
        Self {
            from: 0,
            to: 299,
            zones: [true; 4],
            delay_ms: 0,
            fast: false,
            reads: 3,
            interval_s: 1.0,
            running: false,
            rereading: false,
            control: None,
            message: String::new(),
            started: None,
            elapsed_s: 0.0,
            result_dev: None,
            lines: Vec::new(),
            items: Vec::new(),
            ranges: Vec::new(),
            stopped_early: false,
            last_failed: 0,
            show: Show::Clues,
            filter_zone: None,
            filter_text: String::new(),
            sort_by_clue: false,
            use_floats: false,
            matches: Vec::new(),
            fold_options: false,
        }
    }
}

/// What the window asks the app to do.
pub enum Action {
    None,
    Start,
    Reread,
    Add(Vec<Check>),
    ApplyProfile(Box<Profile>),
}

impl ExploreState {
    /// Ticked zones, in reading order.
    pub fn chosen_zones(&self) -> Vec<Zone> {
        ZONES.iter().zip(self.zones).filter(|(_, on)| *on).map(|((z, _, _), _)| *z).collect()
    }

    fn start_task(&mut self, ctl: Arc<ProbeControl>, rereading: bool) {
        self.running = true;
        self.rereading = rereading;
        self.control = Some(ctl);
        self.message = tr("connexion…", "connecting…").into();
        self.started = Some(Instant::now());
    }

    /// Prepares a new scan (clears the previous result).
    pub fn begin(&mut self, ctl: Arc<ProbeControl>) {
        self.start_task(ctl, false);
        self.elapsed_s = 0.0;
        self.result_dev = None;
        self.lines.clear();
        self.items.clear();
        self.ranges.clear();
        self.matches.clear();
        self.stopped_early = false;
        self.last_failed = 0;
    }

    /// Prepares a re-read of the addresses already found (the result is kept and extended).
    pub fn begin_reread(&mut self, ctl: Arc<ProbeControl>) {
        self.start_task(ctl, true);
    }

    pub fn stop(&self) {
        if let Some(c) = &self.control {
            c.cancel.store(true, Ordering::Relaxed);
            c.pause.store(false, Ordering::Relaxed);
        }
    }

    fn end_task(&mut self) -> bool {
        let cancelled = self.control.as_ref().is_some_and(|c| c.cancel.load(Ordering::Relaxed));
        self.running = false;
        self.rereading = false;
        self.control = None;
        self.message.clear();
        cancelled
    }

    /// The task failed (connection impossible…).
    pub fn fail(&mut self) {
        self.end_task();
    }

    /// Stores the scan: one row per address, then the re-reads. `span`: number of addresses asked per
    /// zone (to know whether the whole zone answers).
    pub fn finish(&mut self, dev: u64, report: &Report, passes: &[Pass], span: u32, table: &[Check]) {
        self.stopped_early = self.end_task();
        self.elapsed_s = self.started.take().map(|t| t.elapsed().as_secs_f64()).unwrap_or(0.0);
        self.result_dev = Some(dev);
        self.lines.clear();
        self.items.clear();
        self.ranges.clear();
        for (zone, _, _) in ZONES {
            for z in report.zones.iter().filter(|z| z.zone == zone.name()) {
                let (key, title) = info(zone);
                let readable: usize = z.ranges.iter().map(|r| r.values.len()).sum();
                // interrupted zone: unknown whether it is sparse, so no bonus
                let dense = !z.complete || span == 0 || readable as f64 >= span as f64 * DENSE;
                let mut line = ZoneLine { title, fc: z.function_code, status: z.status.clone(), complete: z.complete, readable, nonzero: 0, dense };
                for range in &z.ranges {
                    for (i, &value) in range.values.iter().enumerate() {
                        let addr = (range.start as u32 + i as u32) as u16;
                        let present = table.iter().any(|c| c.zone == key && c.address == addr);
                        line.nonzero += (value != 0) as usize;
                        let mut it = Item { zone, key, title, addr, value, min: 0, max: 0, samples: 0, changes: 0, changed_last: false, dense, selected: false, present, float: None };
                        it.add(value);
                        self.items.push(it);
                    }
                }
                self.ranges.push((zone, z.ranges.iter().map(|r| (r.start, r.end)).collect()));
                self.lines.push(line);
            }
        }
        for p in passes {
            self.apply(p);
        }
        self.suggest_floats();
        for it in &mut self.items {
            it.selected = it.suggested();
        }
        self.fold_options = true;
        // no clue anywhere: show everything rather than an empty list
        if self.show == Show::Clues && !self.items.iter().any(|i| i.score() > 0) {
            self.show = Show::All;
        }
    }

    /// Adds one read to each address (addresses missing from this read are left as they are).
    fn apply(&mut self, pass: &Pass) {
        for it in &mut self.items {
            if let Some(v) = pass.iter().find(|(z, _)| *z == it.zone).and_then(|(_, m)| m.get(&it.addr)) {
                it.add(*v);
            }
        }
    }

    /// End of a re-read: the values that just moved get ticked (unless already in the table).
    pub fn finish_reread(&mut self, pass: &Pass, failed: u32) {
        self.end_task();
        self.last_failed = failed;
        self.apply(pass);
        self.suggest_floats();
        for it in &mut self.items {
            if it.changed_last && !it.present {
                it.selected = true;
            }
        }
    }

    /// Marks the pairs of neighbouring registers that read like a float (never overlapping).
    fn suggest_floats(&mut self) {
        let mut i = 0;
        while i < self.items.len() {
            // one run: consecutive addresses of a register zone
            let mut end = i + 1;
            while self.items.get(end).is_some_and(|b| b.key == self.items[i].key && self.items[end - 1].addr.checked_add(1) == Some(b.addr)) {
                end += 1;
            }
            let values: Vec<u16> = self.items[i..end].iter().map(|x| x.value).collect();
            for x in &mut self.items[i..end] {
                x.float = None;
            }
            if matches!(self.items[i].key, "holding" | "input") {
                for (k, pair) in recognize::float_pairs(&values) {
                    self.items[i + k].float = Some(pair);
                }
            }
            i = end;
        }
    }

    /// Compares what answered with the official profiles. `range`: scanned wire addresses.
    pub fn recognize(&mut self, profiles: &[Profile], range: (u16, u16), identity: &[String]) {
        let found = self.items.iter().map(|i| ((i.key.to_string(), i.addr), i.value)).collect();
        let zones: Vec<&str> = self.ranges.iter().map(|(z, _)| info(*z).0).collect();
        self.matches = recognize::matches(profiles, &found, range, &zones, identity);
    }

    /// Total number of addresses to read again.
    pub fn reread_count(&self) -> u32 {
        self.ranges.iter().flat_map(|(_, r)| r).map(|(a, b)| (*b as u32) - (*a as u32) + 1).sum()
    }

    fn visible(&self, i: &Item, base: u32) -> bool {
        if self.filter_zone.is_some_and(|z| z != i.key) {
            return false;
        }
        let keep = match self.show {
            Show::Clues => i.score() > 0,
            Show::NonZero => i.max != 0,
            Show::Varying => i.changes > 0,
            Show::QuietZeros => i.max == 0 && i.changes == 0,
            Show::All => true,
        };
        let t = self.filter_text.trim();
        keep && (t.is_empty() || (i.addr as u32 + base).to_string().contains(t) || i.value.to_string().contains(t))
    }

    /// Number of rows "Add" would create (same pairing as `selected_rows`, without building them:
    /// this runs on every frame).
    fn row_count(&self) -> usize {
        let mut n = 0;
        let mut skip = None;
        for i in &self.items {
            if skip.take() == Some((i.key, i.addr)) || !i.selected || i.present {
                continue;
            }
            if self.use_floats && i.float.is_some() {
                skip = i.addr.checked_add(1).map(|a| (i.key, a));
            }
            n += 1;
        }
        n
    }

    /// Ticked rows, named after the displayed address (`base`: 0 or 1). With the suggested
    /// floats, a pair becomes one row and its second half is not added on its own.
    fn selected_rows(&self, base: u32) -> Vec<Check> {
        let mut rows = Vec::new();
        let mut skip = None;
        for i in &self.items {
            if skip.take() == Some((i.key, i.addr)) || !i.selected || i.present {
                continue;
            }
            let float = i.float.filter(|_| self.use_floats);
            if float.is_some() {
                skip = i.addr.checked_add(1).map(|a| (i.key, a));
            }
            rows.push(Check {
                name: format!("{} {}", i.title, i.addr as u32 + base),
                zone: i.key.into(),
                address: i.addr,
                format: if float.is_some() { DataFormat::F32 } else { DataFormat::U16 },
                order: float.map(|f| f.order).unwrap_or(ByteOrder::Abcd),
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
        rows
    }
}

fn fmt_count(n: u32) -> String {
    // readable thousands separator: 12 345 / 12,345
    let s = n.to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push_str(tr("\u{202F}", ","));
        }
        out.push(ch);
    }
    out
}

/// Draws the window. `base`: displayed numbering of the device (0 or 1).
pub fn window(ctx: &egui::Context, open: &mut bool, st: &mut ExploreState, dev: u64, base: u32, colors: (Color32, Color32, Color32, Color32)) -> Action {
    let (green, red, orange, grey) = colors;
    let level_color = |l: u8| match l {
        0 => grey,
        1 => orange,
        _ => green,
    };
    let level_name = |l: u8| match l {
        0 => tr("faible", "weak"),
        1 => tr("possible", "possible"),
        2 => tr("probable", "likely"),
        _ => tr("fort", "strong"),
    };
    let mut action = Action::None;
    super::OsWindow::new(tr("Scanner la table de l'appareil", "Scan the device table"))
        .id_salt("explore")
        .open(open)
        .default_size([960.0, 720.0])
        // the list handles its own scrolling and height
        .scroll(false)
        .show(ctx, |ui| {
            ui.label(tr(
                "Regbee interroge l'appareil (lecture seule), relit plusieurs fois ce qui répond, puis liste chaque adresse avec ses indices. Tu coches ce qui t'intéresse : seules ces lignes entrent dans la table.",
                "Regbee queries the device (read-only), reads what answers several times, then lists every address with its clues. You tick what you want: only those rows go into the table.",
            ));

            // ---------------------------------------------------------------- settings
            let has_result = st.result_dev == Some(dev);
            let mut header = egui::CollapsingHeader::new(tr("Options d'affinage", "Refine options")).id_salt(("explore_opts", dev)).default_open(!has_result);
            if std::mem::take(&mut st.fold_options) {
                header = header.open(Some(false));
            }
            header.show(ui, |ui| {
                ui.add_enabled_ui(!st.running, |ui| {
                    egui::Grid::new("explore_opts").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                        ui.label(tr("Adresses", "Addresses"));
                        ui.horizontal(|ui| {
                            ui.label(tr("de", "from"));
                            ui.add(egui::DragValue::new(&mut st.from).range(base..=65535));
                            ui.label(tr("à", "to"));
                            ui.add(egui::DragValue::new(&mut st.to).range(base..=65535));
                            for n in [300, 1000, 10000] {
                                if ui.gel_small(format!("{base}–{}", n - 1 + base)).on_hover_text(tr("plage rapide", "quick range")).clicked() {
                                    st.from = base;
                                    st.to = n - 1 + base;
                                }
                            }
                        });
                        ui.end_row();
                        ui.label(tr("Zones", "Zones"));
                        ui.horizontal_wrapped(|ui| {
                            for (i, (z, _, title)) in ZONES.iter().enumerate() {
                                ui.gel_check(&mut st.zones[i], format!("{title} (FC{:02})", z.fc()));
                            }
                        });
                        ui.end_row();
                        ui.label(tr("Lectures", "Reads"));
                        ui.horizontal(|ui| {
                            ui.add(egui::DragValue::new(&mut st.reads).range(1..=20));
                            ui.label(tr("espacées de", "spaced by"));
                            ui.add(egui::DragValue::new(&mut st.interval_s).range(0.2..=60.0).speed(0.1).suffix(" s"));
                            ui.label(RichText::new(tr("plusieurs lectures révèlent les valeurs qui bougent", "several reads reveal the values that move")).small().color(grey));
                        });
                        ui.end_row();
                        ui.label(tr("Pause entre requêtes", "Pause between requests"));
                        ui.horizontal(|ui| {
                            ui.add(egui::DragValue::new(&mut st.delay_ms).range(0..=2000).suffix(" ms"));
                            ui.label(RichText::new(tr("ménage un appareil lent ou une ligne RS-485 chargée", "spares a slow device or a busy RS-485 line")).small().color(grey));
                        });
                        ui.end_row();
                        ui.label(tr("Précision", "Precision"));
                        ui.horizontal(|ui| {
                            ui.gel_radio(&mut st.fast, false, tr("Exacte", "Exact"));
                            ui.gel_radio(&mut st.fast, true, tr("Rapide", "Fast"))
                                .on_hover_text(tr("Ne détaille pas les petits blocs refusés : beaucoup moins de requêtes sur une grande plage, mais une adresse isolée peut manquer.", "Does not detail small refused blocks: far fewer requests over a large range, but an isolated address may be missed."));
                        });
                        ui.end_row();
                    });
                    if st.to < st.from {
                        st.to = st.from;
                    }
                });
            });

            // ---------------------------------------------------------------- commands + progress
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if st.running {
                    let paused = st.control.as_ref().is_some_and(|c| c.pause.load(Ordering::Relaxed));
                    let pause_btn = if paused { Gel::new(tr("▶ Reprendre", "▶ Resume")).go() } else { Gel::new(tr("Pause", "Pause")).wait() };
                    if ui.add(pause_btn).clicked() {
                        if let Some(c) = &st.control {
                            c.pause.store(!paused, Ordering::Relaxed);
                        }
                    }
                    if ui.add(Gel::new(tr("■ Arrêter", "■ Stop")).stop()).on_hover_text(tr("garde ce qui a déjà été lu", "keeps what was already read")).clicked() {
                        st.stop();
                    }
                } else {
                    let ok = st.zones.iter().any(|z| *z);
                    let label = if has_result { tr("▶ Relancer le scan", "▶ Run the scan again") } else { tr("▶ Lancer le scan", "▶ Start the scan") };
                    if ui.add_enabled(ok, Gel::new(label).go()).clicked() {
                        action = Action::Start;
                    }
                    if has_result && !st.items.is_empty() {
                        if ui
                            .gel(tr("↻ Relire maintenant", "↻ Read again now"))
                            .on_hover_text(tr(
                                "Relit les adresses trouvées et compare. Astuce : fais bouger l'installation (force une valeur, démarre un moteur…) puis relis : ce qui a changé ressort et se coche.",
                                "Reads the found addresses again and compares. Tip: make the installation move (force a value, start a motor…) then read again: what changed stands out and gets ticked.",
                            ))
                            .clicked()
                        {
                            action = Action::Reread;
                        }
                    }
                    if !ok {
                        ui.label(RichText::new(tr("coche au moins une zone", "tick at least one zone")).color(orange));
                    }
                }
            });
            if st.running {
                if let Some(c) = &st.control {
                    let (done, total, found) = (c.done.load(Ordering::Relaxed), c.total.load(Ordering::Relaxed), c.found.load(Ordering::Relaxed));
                    let paused = c.pause.load(Ordering::Relaxed);
                    let secs = st.started.map(|t| t.elapsed().as_secs()).unwrap_or(0);
                    let mut text = format!("{} / {} {}", fmt_count(done), fmt_count(total), tr("adresses", "addresses"));
                    if !st.rereading {
                        text += &format!(" · {} {}", fmt_count(found), tr("trouvée(s)", "found"));
                    }
                    text += &format!(" · {secs} s");
                    if paused {
                        text += tr(" · en pause", " · paused");
                    }
                    // percentage in the bar, details next to it: a long text would spill out of the filled part
                    super::aqua::progress(ui, c.fraction(), !paused, ui.available_width());
                    ui.label(RichText::new(text).color(if paused { orange } else { ui.visuals().text_color() }));
                }
                ui.label(RichText::new(&st.message).small().color(grey));
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }

            if !has_result {
                return;
            }

            // ---------------------------------------------------------------- per-zone summary
            ui.separator();
            ui.horizontal(|ui| {
                ui.label(RichText::new(tr("Résultat", "Result")).strong());
                ui.label(RichText::new(format!("{} {:.1} s", tr("scan en", "scan in"), st.elapsed_s)).small().color(grey));
                if st.stopped_early {
                    ui.label(RichText::new(tr("arrêté avant la fin : résultat partiel", "stopped before the end: partial result")).color(orange));
                }
                if st.last_failed > 0 {
                    ui.label(RichText::new(format!("{} {}", st.last_failed, tr("bloc(s) non relu(s) à la dernière lecture", "block(s) not read at the last read"))).small().color(orange));
                }
            });
            egui::Grid::new("explore_lines").striped(true).num_columns(5).show(ui, |ui| {
                for l in &st.lines {
                    ui.label(format!("{} (FC{:02})", l.title, l.fc));
                    ui.label(format!("{} {}", fmt_count(l.readable as u32), tr("lisible(s)", "readable")));
                    ui.label(format!("{} {}", fmt_count(l.nonzero as u32), tr("non nulle(s)", "non-zero")));
                    if l.readable > 0 {
                        let (t, tip) = if l.dense {
                            (tr("répond partout", "answers everywhere"), tr("Presque toute la plage répond (mémoire d'automate) : être lisible n'y est pas un indice.", "Almost the whole range answers (PLC memory): being readable is no clue there."))
                        } else {
                            (tr("clairsemée", "sparse"), tr("L'appareil refuse une partie de la plage : les adresses qui répondent sont celles qu'il déclare.", "The device refuses part of the range: the answering addresses are the ones it declares."))
                        };
                        ui.label(RichText::new(t).small().color(grey)).on_hover_text(tip);
                    } else {
                        ui.label("");
                    }
                    let col = if !l.complete { red } else if l.status.starts_with("ok") { green } else { grey };
                    ui.label(RichText::new(&l.status).color(col));
                    ui.end_row();
                }
            });
            let total = st.items.len();
            if total == 0 {
                ui.label(RichText::new(tr("Aucune adresse lisible dans cette plage.", "No readable address in this range.")).color(grey));
                return;
            }
            let reads = st.items.iter().map(|i| i.samples).max().unwrap_or(1);
            let varying = st.items.iter().filter(|i| i.changes > 0).count();
            ui.label(
                RichText::new(format!(
                    "{reads} {} · {} {}{}",
                    tr("lecture(s)", "read(s)"),
                    fmt_count(varying as u32),
                    tr("adresse(s) qui varient", "changing address(es)"),
                    if reads < 2 { tr(" (une seule lecture : impossible de voir ce qui bouge, utilise « Relire maintenant »)", " (a single read: cannot see what moves, use “Read again now”)") } else { "" }
                ))
                .small()
                .color(grey),
            );

            // ---------------------------------------------------------------- official profiles
            for m in st.matches.iter().take(3) {
                ui.horizontal_wrapped(|ui| {
                    let p = &m.profile;
                    let name = [p.manufacturer.as_str(), p.model.as_str(), p.name.as_str()].iter().filter(|s| !s.trim().is_empty()).cloned().collect::<Vec<_>>().join(" · ");
                    ui.label(RichText::new(format!("{} {name}", tr("Ressemble à :", "Looks like:"))).strong().color(green));
                    let mut why = format!("{} / {} {}", m.answering, m.tested, tr("lignes du profil répondent", "rows of the profile answer"));
                    if m.identified {
                        why += tr(" · modèle annoncé par l'appareil", " · model announced by the device");
                    }
                    ui.label(RichText::new(why).small().color(grey));
                    if ui.add_enabled(!st.running, Gel::new(tr("Appliquer ce profil", "Apply this profile")).small()).on_hover_text(tr("Ajoute ses lignes à la table. C'est une ressemblance, pas une certitude : vérifie les valeurs.", "Adds its rows to the table. A likeness, not a certainty: check the values.")).clicked() {
                        action = Action::ApplyProfile(Box::new(p.clone()));
                    }
                });
            }

            // ---------------------------------------------------------------- filters + selection
            ui.horizontal_wrapped(|ui| {
                ui.label(tr("Afficher", "Show"));
                egui::ComboBox::from_id_salt("explore_show").selected_text(st.show.label()).show_ui(ui, |ui| {
                    for s in [Show::Clues, Show::NonZero, Show::Varying, Show::QuietZeros, Show::All] {
                        ui.choice_value(&mut st.show, s, s.label());
                    }
                });
                egui::ComboBox::from_id_salt("explore_fz")
                    .selected_text(st.filter_zone.map(title_of_key).unwrap_or(tr("Toutes les zones", "All zones")))
                    .show_ui(ui, |ui| {
                        ui.choice_value(&mut st.filter_zone, None, tr("Toutes les zones", "All zones"));
                        for (_, key, title) in ZONES {
                            if st.items.iter().any(|i| i.key == key) {
                                ui.choice_value(&mut st.filter_zone, Some(key), title);
                            }
                        }
                    });
                ui.add(egui::TextEdit::singleline(&mut st.filter_text).align(egui::Align2::LEFT_CENTER).hint_text(tr("adresse ou valeur…", "address or value…")).desired_width(120.0));
                ui.gel_check(&mut st.sort_by_clue, tr("Trier par indice", "Sort by clue"));
            });
            if st.show == Show::QuietZeros {
                ui.label(RichText::new(tr(
                    "Ces adresses sont restées à 0 : beaucoup sont inutilisées, mais un compteur, une alarme ou une consigne peut valoir 0 en ce moment. Fais bouger l'installation et relis avant de les écarter.",
                    "These addresses stayed at 0: many are unused, but a counter, an alarm or a setpoint can be 0 right now. Make the installation move and read again before discarding them.",
                )).small().color(orange));
            }
            let mut visible: Vec<usize> = (0..st.items.len()).filter(|&i| st.visible(&st.items[i], base)).collect();
            if st.sort_by_clue {
                visible.sort_by_key(|&i| std::cmp::Reverse(st.items[i].score()));
            }
            ui.horizontal_wrapped(|ui| {
                if ui.gel_small(tr("Tout cocher", "Tick all")).on_hover_text(tr("les lignes affichées", "the rows shown")).clicked() {
                    for &i in &visible {
                        st.items[i].selected = true;
                    }
                }
                if ui.gel_small(tr("Tout décocher", "Untick all")).on_hover_text(tr("les lignes affichées", "the rows shown")).clicked() {
                    for &i in &visible {
                        st.items[i].selected = false;
                    }
                }
                if ui.gel_small(tr("Cocher les suggestions", "Tick suggestions")).on_hover_text(tr("non nulles ou qui varient", "non-zero or changing")).clicked() {
                    for it in &mut st.items {
                        it.selected = it.suggested();
                    }
                }
                ui.label(RichText::new(format!("{} {} / {}", fmt_count(visible.len() as u32), tr("affichée(s)", "shown"), fmt_count(total as u32))).small().color(grey));
            });

            // ---------------------------------------------------------------- list
            let row_h = ui.text_style_height(&egui::TextStyle::Body) + 6.0;
            let widths = [24.0, 64.0, 74.0, 62.0, 62.0, 96.0, 118.0, 64.0, 56.0, 130.0];
            ui.horizontal(|ui| {
                let heads = ["", tr("Indice", "Clue"), tr("Zone", "Zone"), tr("Adresse", "Address"), tr("Valeur", "Value"), tr("Min → max", "Min → max"), tr("Lectures", "Reads"), "Hex", tr("Signé", "Signed"), tr("Suggestion", "Suggestion")];
                for (w, h) in widths.iter().zip(heads) {
                    ui.add_sized([*w, row_h], egui::Label::new(RichText::new(h).small().color(grey)));
                }
            });
            // remaining room minus the legend and the "Add" button
            let list_h = (ui.available_height() - 112.0).clamp(80.0, 420.0);
            egui::ScrollArea::vertical().max_height(list_h).auto_shrink([false, true]).show_rows(ui, row_h, visible.len(), |ui, range| {
                for &i in &visible[range] {
                    let it = &mut st.items[i];
                    let (score, why) = it.clues();
                    let lv = level(score);
                    ui.horizontal(|ui| {
                        ui.add_enabled_ui(!it.present, |ui| {
                            ui.add_sized([widths[0], row_h], |ui: &mut egui::Ui| super::aqua::check(ui, &mut it.selected, ""));
                        });
                        // clue: 3 dots coloured by level; the tooltip gives the reasons
                        let dots: String = (0..3).map(|k| if k < lv { '●' } else { '○' }).collect();
                        ui.add_sized([widths[1], row_h], egui::Label::new(RichText::new(dots).color(level_color(lv))).sense(egui::Sense::hover()))
                            .on_hover_text(format!("{} {} ({score})\n{}", tr("Indice", "Clue"), level_name(lv), why.join("\n")));
                        let col = if it.present { grey } else { ui.visuals().text_color() };
                        let cell = |ui: &mut egui::Ui, w: f32, t: String, c: Color32| {
                            ui.add_sized([w, row_h], egui::Label::new(RichText::new(t).color(c)));
                        };
                        cell(ui, widths[2], it.title.to_string(), col);
                        cell(ui, widths[3], (it.addr as u32 + base).to_string(), col);
                        cell(ui, widths[4], it.value.to_string(), if it.changed_last { green } else { col });
                        cell(ui, widths[5], if it.min == it.max { "—".into() } else { format!("{} → {}", it.min, it.max) }, col);
                        let (reads_txt, reads_col) = if it.changed_last {
                            (format!("↻ {}", tr("vient de changer", "just changed")), green)
                        } else if it.changes > 0 {
                            (format!("{} {}/{}", tr("varie", "changes"), it.changes, it.samples.saturating_sub(1)), green)
                        } else if it.samples > 1 {
                            (format!("{} ×{}", tr("identique", "identical"), it.samples), grey)
                        } else {
                            (tr("1 lecture", "1 read").to_string(), grey)
                        };
                        cell(ui, widths[6], reads_txt, if it.present { grey } else { reads_col });
                        let bits = matches!(it.key, "coil" | "discrete");
                        cell(ui, widths[7], if bits { "—".into() } else { format!("0x{:04X}", it.value) }, col);
                        cell(ui, widths[8], if bits { "—".into() } else { (it.value as i16).to_string() }, col);
                        let hint = it.float.map(|f| format!("float {} ≈ {}", format!("{:?}", f.order).to_uppercase(), regbee::conv::scaled_num(f.value, 1.0, 0.0))).unwrap_or_default();
                        ui.add_sized([widths[9], row_h], egui::Label::new(RichText::new(hint).small().color(orange)).sense(egui::Sense::hover()))
                            .on_hover_text(tr("Cette adresse et la suivante, lues ensemble, ressemblent à un nombre à virgule sur 32 bits. Modbus n'indique pas les types : à vérifier.", "This address and the next one, read together, look like a 32-bit float. Modbus does not give types: check it."));
                        if it.present {
                            ui.label(RichText::new(tr("★ dans la table", "★ in the table")).small().color(grey));
                        }
                    });
                }
            });
            ui.label(
                RichText::new(tr(
                    "Indice ● : lisible dans une zone clairsemée · ● : non nulle · ●● : varie. Ce sont des indices, pas des preuves : une valeur identique peut être une constante, une mesure stable ou un registre inutilisé. Survole les points pour le détail.",
                    "Clue ●: readable in a sparse zone · ●: non-zero · ●●: changes. These are clues, not proof: an identical value can be a constant, a stable measurement or an unused register. Hover the dots for details.",
                ))
                .small()
                .color(grey),
            );

            // ---------------------------------------------------------------- add
            ui.separator();
            let floats = st.items.iter().filter(|i| i.float.is_some()).count();
            if floats > 0 {
                ui.gel_check(&mut st.use_floats, format!("{} ({floats})", tr("Ajouter les flottants suggérés en une ligne de 32 bits", "Add the suggested floats as one 32-bit row")));
            }
            let n = st.row_count();
            ui.horizontal(|ui| {
                if ui.add_enabled(n > 0 && !st.running, Gel::new(format!("{} {} {}", tr("Ajouter", "Add"), fmt_count(n as u32), tr("ligne(s) à la table", "row(s) to the table"))).primary()).clicked() {
                    action = Action::Add(st.selected_rows(base));
                }
                ui.label(RichText::new(format!("{} {}", fmt_count(n as u32), tr("sélectionnée(s)", "selected"))).color(grey));
            });
        });
    action
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(values: &[u16], dense: bool) -> Item {
        let mut it = Item { zone: Zone::HoldingRegisters, key: "holding", title: "Holding", addr: 0, value: 0, min: 0, max: 0, samples: 0, changes: 0, changed_last: false, dense, selected: false, present: false, float: None };
        for &v in values {
            it.add(v);
        }
        it
    }

    #[test]
    fn suggested_floats_become_one_row() {
        let r = regbee::decode::encode(230.5, DataFormat::F32, ByteOrder::Abcd).unwrap();
        let mut st = ExploreState::default();
        for (addr, v) in [(10, r[0]), (11, r[1]), (12, 7)] {
            let mut it = item(&[v], false);
            (it.addr, it.selected) = (addr, true);
            st.items.push(it);
        }
        st.suggest_floats();
        assert_eq!(st.selected_rows(0).len(), 3, "never applied without asking");
        st.use_floats = true;
        let rows = st.selected_rows(1);
        assert_eq!(rows.iter().map(|c| (c.address, c.format)).collect::<Vec<_>>(), vec![(10, DataFormat::F32), (12, DataFormat::U16)]);
        assert_eq!((rows[0].name.as_str(), st.row_count()), ("Holding 11", 2));
    }

    #[test]
    fn clues_score() {
        assert_eq!(item(&[0], true).score(), 0, "zero in a full memory: no clue");
        assert_eq!(item(&[0], false).score(), 1, "zero but declared (sparse zone)");
        assert_eq!(item(&[50, 50, 50], true).score(), 1, "non-zero and stable");
        assert_eq!(item(&[0, 0, 3], true).score(), 3, "0 now or before, but it moved");
        assert_eq!(item(&[1, 2, 3], false).score(), 4);
        for (v, d) in [(&[0u16][..], true), (&[0], false), (&[5, 5], true), (&[0, 3], false), (&[1, 2, 3], false)] {
            let it = item(v, d);
            assert_eq!(it.score(), it.clues().0, "fast and detailed scores must agree");
        }
        let it = item(&[5, 7, 5], true);
        assert_eq!((it.min, it.max, it.changes, it.changed_last), (5, 7, 2, true));
        assert!(item(&[0, 4, 0], true).suggested(), "value at 0 now but it changed: suggested");
        assert!(!item(&[0, 0], false).suggested());
    }
}
