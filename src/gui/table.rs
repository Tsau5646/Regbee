//! Exchange table of a device: resizable columns, rows tinted by group, fixed actions column on
//! the right.

use crate::aqua::AquaUi;
use crate::view::{Line, SortBy};
use eframe::egui::{self, pos2, Color32, Rect, RichText, UiBuilder};
use egui_extras::{Column, TableBuilder};
use regbee::address::{format_address, parse_address, AddrMode};
use regbee::decode::{ByteOrder, DataFormat};
use regbee::history::{plottable, History, Key};
use regbee::prefs::{Cols, Lang, UiMode};
use regbee::project::{Device, Group};
use regbee::verify::{Check, CheckResult};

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
pub const ROW_H: f32 = 28.0;
const HEAD_H: f32 = 26.0;
/// Width of the fixed column that holds the comparison star.
const ACT_W: f32 = 56.0;

/// Colours offered for new groups.
pub const GROUP_COLORS: [[u8; 3]; 8] = [
    [66, 133, 244], [52, 168, 83], [251, 188, 5], [234, 67, 53], [171, 71, 188], [0, 172, 193], [255, 112, 67], [141, 110, 99],
];

// ------------------------------------------------------------------ type × size

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Unsigned,
    Signed,
    Float,
    Text,
    Hex,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Size {
    B8Hi,
    B8Lo,
    B16,
    B32,
    B64,
}

pub fn kind_size(f: DataFormat) -> (Kind, Size) {
    use DataFormat::*;
    match f {
        U8Hi => (Kind::Unsigned, Size::B8Hi),
        U8Lo => (Kind::Unsigned, Size::B8Lo),
        U16 => (Kind::Unsigned, Size::B16),
        U32 => (Kind::Unsigned, Size::B32),
        U64 => (Kind::Unsigned, Size::B64),
        I8Hi => (Kind::Signed, Size::B8Hi),
        I8Lo => (Kind::Signed, Size::B8Lo),
        I16 => (Kind::Signed, Size::B16),
        I32 => (Kind::Signed, Size::B32),
        I64 => (Kind::Signed, Size::B64),
        F32 => (Kind::Float, Size::B32),
        F64 => (Kind::Float, Size::B64),
        Ascii => (Kind::Text, Size::B16),
        Hex => (Kind::Hex, Size::B16),
    }
}

/// Matching format; `None` if the combination does not exist (e.g. 16-bit float).
pub fn make_format(k: Kind, s: Size) -> Option<DataFormat> {
    use DataFormat::*;
    Some(match (k, s) {
        (Kind::Unsigned, Size::B8Hi) => U8Hi,
        (Kind::Unsigned, Size::B8Lo) => U8Lo,
        (Kind::Unsigned, Size::B16) => U16,
        (Kind::Unsigned, Size::B32) => U32,
        (Kind::Unsigned, Size::B64) => U64,
        (Kind::Signed, Size::B8Hi) => I8Hi,
        (Kind::Signed, Size::B8Lo) => I8Lo,
        (Kind::Signed, Size::B16) => I16,
        (Kind::Signed, Size::B32) => I32,
        (Kind::Signed, Size::B64) => I64,
        (Kind::Float, Size::B32) => F32,
        (Kind::Float, Size::B64) => F64,
        (Kind::Text, _) => Ascii,
        (Kind::Hex, _) => Hex,
        _ => return None,
    })
}

/// Changes the type while keeping a valid size (float: 32 or 64 bits only).
fn with_kind(f: DataFormat, k: Kind) -> DataFormat {
    let (_, s) = kind_size(f);
    make_format(k, s).or_else(|| make_format(k, Size::B32)).unwrap_or(f)
}

fn kind_label(k: Kind, lang: Lang) -> &'static str {
    match k {
        Kind::Unsigned => lang.pick("Non signé", "Unsigned"),
        Kind::Signed => lang.pick("Signé", "Signed"),
        Kind::Float => lang.pick("Flottant", "Float"),
        Kind::Text => lang.pick("Texte", "Text"),
        Kind::Hex => "Hex",
    }
}

fn size_label(s: Size, lang: Lang) -> &'static str {
    match s {
        Size::B8Hi => lang.pick("8 bits (fort)", "8 bits (high)"),
        Size::B8Lo => lang.pick("8 bits (faible)", "8 bits (low)"),
        Size::B16 => "16 bits",
        Size::B32 => "32 bits",
        Size::B64 => "64 bits",
    }
}

pub fn zone_label(z: &str) -> &'static str {
    match z {
        "input" => "Input (FC04)",
        "coil" => "Coil (FC01)",
        "discrete" => "Discrete (FC02)",
        _ => "Holding (FC03)",
    }
}

// ------------------------------------------------------------------ columns

#[derive(Clone, Copy, PartialEq, Eq)]
enum Col {
    Status,
    Name,
    Zone,
    Addr,
    Bit,
    Kind,
    Size,
    Order,
    Coef,
    Offset,
    Group,
    Value,
    Unit,
    Raw,
    Trend,
}

impl Col {
    fn sort_by(self) -> Option<SortBy> {
        Some(match self {
            Col::Name => SortBy::Name,
            Col::Zone => SortBy::Zone,
            Col::Addr => SortBy::Address,
            Col::Kind => SortBy::Format,
            Col::Group => SortBy::Group,
            Col::Value => SortBy::Value,
            _ => return None,
        })
    }

    fn width(self) -> f32 {
        match self {
            Col::Status => 70.0,
            Col::Name => 160.0,
            Col::Zone => 140.0,
            Col::Addr => 96.0,
            Col::Bit => 96.0,
            Col::Kind => 108.0,
            Col::Size => 120.0,
            Col::Order => 86.0,
            Col::Coef | Col::Offset => 66.0,
            Col::Group => 100.0,
            Col::Value => 150.0,
            Col::Unit => 64.0,
            Col::Raw => 120.0,
            Col::Trend => 110.0,
        }
    }

    fn title(self, lang: Lang) -> &'static str {
        match self {
            Col::Status => "",
            Col::Name => lang.pick("Nom", "Name"),
            Col::Zone => "Zone",
            Col::Addr => lang.pick("Adresse", "Address"),
            Col::Bit => "Bit",
            Col::Kind => "Type",
            Col::Size => lang.pick("Taille", "Size"),
            Col::Order => lang.pick("Ordre", "Order"),
            Col::Coef => "Coef.",
            Col::Offset => lang.pick("Décalage", "Offset"),
            Col::Group => lang.pick("Groupe", "Group"),
            Col::Value => lang.pick("Valeur lue", "Value"),
            Col::Unit => lang.pick("Unité", "Unit"),
            Col::Raw => lang.pick("Brut", "Raw"),
            Col::Trend => lang.pick("Tendance", "Trend"),
        }
    }
}

/// Name of an optional column (for the "empty columns hidden" note).
pub fn col_name(key: &str, lang: Lang) -> &'static str {
    match key {
        "scale" => lang.pick("Coef./décalage", "Scale/offset"),
        "unit" => lang.pick("Unité", "Unit"),
        _ => lang.pick("Brut", "Raw"),
    }
}

/// Columns to show for the mode, minus the empty ones if asked. Also returns the columns hidden
/// because they are empty (`"scale"`, `"unit"`, `"raw"`).
pub fn resolve_cols(mode: UiMode, custom: &Cols, hide_empty: bool, dev: &Device, results: &[CheckResult]) -> (Cols, Vec<&'static str>) {
    let mut c = match mode {
        UiMode::Expert => Cols::ALL,
        UiMode::Simple => Cols { zone: false, addr: true, fmt: true, scale: false, unit: true, raw: false, trend: false },
        UiMode::Custom => *custom,
    };
    let mut hidden = vec![];
    if hide_empty && !dev.table.is_empty() {
        if c.scale && dev.table.iter().all(|r| r.scale == 1.0 && r.offset == 0.0) {
            c.scale = false;
            hidden.push("scale");
        }
        if c.unit && dev.table.iter().all(|r| r.unit.is_empty()) {
            c.unit = false;
            hidden.push("unit");
        }
        // "raw" is only empty if the device was read and returned nothing
        if c.raw && !results.is_empty() && results.iter().all(|r| r.raw.is_empty()) {
            c.raw = false;
            hidden.push("raw");
        }
    }
    (c, hidden)
}

fn column_list(c: &Cols, mode: UiMode) -> Vec<Col> {
    let mut v = vec![Col::Status, Col::Name];
    if c.zone {
        v.push(Col::Zone);
    }
    if c.addr {
        v.push(Col::Addr);
    }
    // bits or number: always shown, it is the most telling choice for the user
    v.push(Col::Bit);
    if c.fmt {
        v.extend([Col::Kind, Col::Size, Col::Order]);
    }
    if c.scale {
        v.extend([Col::Coef, Col::Offset]);
    }
    if mode != UiMode::Simple {
        v.push(Col::Group);
    }
    v.push(Col::Value);
    if c.unit {
        v.push(Col::Unit);
    }
    if c.trend {
        v.push(Col::Trend);
    }
    if c.raw {
        v.push(Col::Raw);
    }
    v
}

/// "Bit" column. Ticked: the Value column shows bits instead of a number, either all of them (a
/// word of on/off inputs / outputs) or a single one (one row per function).
fn bit_cell(ui: &mut egui::Ui, c: &mut Check, dev_id: u64, i: usize, lang: Lang) {
    if c.is_bit_zone() {
        // coils / discrete inputs: one bit per address, already on/off
        let mut on = true;
        ui.add_enabled_ui(false, |ui| crate::aqua::check(ui, &mut on, "")).response.on_hover_text(lang.pick("Zone bobines / entrées TOR : chaque adresse est déjà un bit.", "Coil / discrete input zone: each address is already a bit."));
        return;
    }
    let tip = lang.pick("Afficher des bits au lieu d'un nombre (entrées / sorties TOR)", "Show bits instead of a number (digital inputs / outputs)");
    if crate::aqua::check(ui, &mut c.bits, "").on_hover_text(tip).changed() {
        if !c.bits {
            c.bit = None;
        } else if !matches!(regbee::conv::int_layout(c.format), Some((b, _)) if b <= 32) {
            // the bit view needs an 8- to 32-bit integer
            c.format = DataFormat::U16;
        }
    }
    if !c.bits {
        return;
    }
    let width = regbee::conv::int_layout(c.format).map(|x| x.0).unwrap_or(16) as u8;
    let all = lang.pick("tous", "all");
    let shown = c.single_bit().map(|n| format!("Bit {n}")).unwrap_or_else(|| all.to_string());
    egui::ComboBox::from_id_salt(("bit", dev_id, i)).selected_text(shown).width((ui.available_width() - 6.0).max(40.0)).show_ui(ui, |ui| {
        if ui.choice_label(c.single_bit().is_none(), all).on_hover_text(lang.pick("Tous les bits, en cases (vert = 1)", "All the bits, as boxes (green = 1)")).clicked() {
            c.bit = None;
        }
        for n in 0..width {
            if ui.choice_label(c.single_bit() == Some(n), format!("Bit {n}")).clicked() {
                c.bit = Some(n);
            }
        }
    });
}

// ------------------------------------------------------------------ table

pub struct TableOpts<'a> {
    pub lang: Lang,
    pub addr_mode: AddrMode,
    /// Changes to reset the column widths.
    pub width_gen: u32,
    pub results: &'a [CheckResult],
    pub cols: Cols,
    pub mode: UiMode,
    /// Row pinned for the comparison (one entry per row).
    pub pinned: &'a [bool],
    /// Rows whose value changed since the frozen point: row → previous value.
    pub changed: &'a std::collections::HashMap<usize, String>,
    /// Is writing enabled for this device? (colours the write button)
    pub write_on: bool,
    /// Values read during the live view, for the curves.
    pub history: Option<&'a History>,
    pub selected: &'a std::collections::BTreeSet<usize>,
    /// Lines to draw, already sorted and folded.
    pub lines: &'a [Line],
    pub sort: Option<(SortBy, bool)>,
}

pub struct TableOut {
    /// Row whose star was clicked.
    pub toggle_pin: Option<usize>,
    /// Row whose write button was clicked.
    pub write_row: Option<usize>,
    /// (moved row, target row) after a drag and drop
    pub moved: Option<(usize, usize)>,
    /// Row whose raw value was clicked (opens the readings table).
    pub open_raw: Option<usize>,
    /// Row whose curve was clicked.
    pub open_trend: Option<usize>,
    /// Row whose check box was clicked (with Shift held).
    pub check: Option<(usize, bool)>,
    /// Row clicked outside its fields: (row, Shift, Cmd / Ctrl).
    pub click: Option<(usize, bool, bool)>,
    /// The check box of the header: select everything, or nothing.
    pub check_all: Option<bool>,
    /// Column title clicked.
    pub sort_by: Option<SortBy>,
    /// Group band clicked: fold or unfold.
    pub fold: Option<String>,
    /// Check box of a group band: (its rows, ticked).
    pub check_group: Option<(Vec<usize>, bool)>,
    /// A bit (or a coil) clicked to be written: (row, bit of the word, new state).
    pub set_bit: Option<(usize, Option<u32>, bool)>,
}

/// Draws the table. Edits are made directly in `dev`.
pub fn table_ui(ui: &mut egui::Ui, dev: &mut Device, o: &TableOpts) -> TableOut {
    let lang = o.lang;
    let mut out = TableOut { toggle_pin: None, write_row: None, moved: None, open_raw: None, open_trend: None, check: None, click: None, check_all: None, sort_by: None, fold: None, check_group: None, set_bit: None };
    let base = dev.conn.address_base.min(1);
    let dev_id = dev.id;
    let cols = column_list(&o.cols, o.mode);
    // the stored widths depend on the column list: another list starts afresh
    // words shown bit by bit need room for cells that can be clicked
    let strips = o.write_on && dev.table.iter().any(|c| c.bits && c.single_bit().is_none() && !c.is_bit_zone());
    let sig: u32 = cols.iter().fold(strips as u32, |a, c| a.wrapping_mul(31).wrapping_add(*c as u32 + 1));

    let mut full = ui.available_rect_before_wrap();
    // the content above may be wider than the window: stay in the visible area
    full = full.intersect(ui.clip_rect());
    // no star in the simple mode: the table takes the whole width
    let act_w = if o.mode == UiMode::Simple { 0.0 } else { ACT_W };
    let split = (full.max.x - act_w).max(full.min.x + 100.0);
    // content inside the one-pixel frame: the horizontal scroll bar stays inside
    let inner = full.shrink(1.0);
    let left = Rect::from_min_max(inner.min, pos2(split, inner.max.y));
    let right = Rect::from_min_max(pos2(split, inner.min.y), inner.max);
    let mut lui = ui.new_child(UiBuilder::new().max_rect(left));
    let mut rui = ui.new_child(UiBuilder::new().max_rect(right));
    ui.advance_cursor_after_rect(full);

    // list look: list background, gradient header, striped rows
    let pal = crate::style::pal();
    ui.painter().rect_filled(full, 0.0, ui.visuals().extreme_bg_color);
    let head = Rect::from_min_size(inner.min, egui::vec2(inner.width(), HEAD_H));
    let (h_top, h_bottom, h_line) = pal.list_head;
    let head_segs = [(0.0, h_top, 1.0, h_bottom)];
    ui.painter().add(egui::Shape::mesh(crate::aqua::gradient_mesh(head, 0.0, &head_segs)));
    ui.painter().hline(head.x_range(), head.bottom() - 0.5, egui::Stroke::new(1.0, h_line));
    // the frame is painted over the content, at the end
    let frame = full;

    // line before the actions column (its background is the list's)
    if act_w > 0.0 {
        ui.painter().vline(right.min.x, right.y_range(), ui.visuals().widgets.noninteractive.bg_stroke);
    }

    let n = dev.table.len();
    let groups: Vec<Group> = dev.groups.clone();
    let mut offset_y = 0.0;

    egui::ScrollArea::horizontal().auto_shrink([false, false]).show(&mut lui, |ui| {
        let painter = ui.painter().clone();
        let accent = ui.visuals().selection.bg_fill;
        let mut tb = TableBuilder::new(ui)
            .id_salt(("regbee-table", dev_id, o.width_gen, sig))
            .striped(true)
            .resizable(true)
            .sense(egui::Sense::click())
            .auto_shrink([false, false])
            .cell_layout(egui::Layout::left_to_right(egui::Align::Center));
        for (k, c) in cols.iter().enumerate() {
            tb = tb.column(if *c == Col::Status {
                Column::exact(c.width())
            } else if k + 1 == cols.len() {
                Column::remainder().at_least(c.width()).clip(true)
            } else {
                Column::initial(if *c == Col::Value && strips { 225.0 } else { c.width() }).at_least(36.0).resizable(true).clip(true)
            });
        }
        let res = tb
            .header(HEAD_H, |mut h| {
                for c in &cols {
                    h.col(|ui| {
                        if *c == Col::Status {
                            ui.add_space(4.0);
                            let mut all = n > 0 && o.selected.len() == n;
                            if ui.gel_check(&mut all, "").on_hover_text(lang.pick("Tout sélectionner / désélectionner", "Select / unselect all")).changed() {
                                out.check_all = Some(all);
                            }
                        }
                        let title = RichText::new(c.title(lang)).family(crate::style::semibold()).size(12.0).color(grey());
                        match c.sort_by() {
                            Some(by) => {
                                let arrow = match o.sort {
                                    Some((s, up)) if s == by => if up { " ▲" } else { " ▼" },
                                    _ => "",
                                };
                                let title = RichText::new(format!("{}{arrow}", c.title(lang))).family(crate::style::semibold()).size(12.0).color(grey());
                                let tip = lang.pick("Trier (affichage seul) : croissant, décroissant, puis ordre de la table", "Sort (display only): ascending, descending, then the table's order");
                                if ui.add(egui::Label::new(title).sense(egui::Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tip).clicked() {
                                    out.sort_by = Some(by);
                                }
                            }
                            None => {
                                ui.label(title);
                            }
                        }
                    });
                }
            })
            .body(|body| {
                body.rows(ROW_H, o.lines.len(), |mut row| {
                    // rows are clickable (selection): no full-strength hover colour under the text
                    row.set_hovered(false);
                    let i = match &o.lines[row.index()] {
                        Line::Row(i) => *i,
                        Line::Header { group, rows, open } => {
                            let color = groups.iter().find(|g| &g.name == group).map(|g| Color32::from_rgb(g.color[0], g.color[1], g.color[2]));
                            let shown = if group.is_empty() { lang.pick("Sans groupe", "No group").to_string() } else { group.clone() };
                            for col in &cols {
                                row.col(|ui| {
                                    paint_row_tint(ui, false, false, color.or(Some(grey())), *col == Col::Status);
                                    if *col == Col::Status {
                                        ui.add_space(4.0);
                                        let mut all = rows.iter().all(|r| o.selected.contains(r));
                                        if ui.gel_check(&mut all, "").on_hover_text(lang.pick("Sélectionner le groupe", "Select the group")).changed() {
                                            out.check_group = Some((rows.clone(), all));
                                        }
                                    } else if *col == Col::Name {
                                        let text = format!("{} {shown} ({})", if *open { "▾" } else { "▸" }, rows.len());
                                        if ui.add(egui::Label::new(RichText::new(text).family(crate::style::semibold())).sense(egui::Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                            out.fold = Some(group.clone());
                                        }
                                    }
                                });
                            }
                            if row.response().clicked() {
                                out.fold = Some(group.clone());
                            }
                            return;
                        }
                    };
                    let tint = group_color_fn(&groups, &dev.table[i]);
                    let r = o.results.get(i);
                    let c = &mut dev.table[i];
                    let numeric = !c.is_bit_zone();
                    let (kind, size) = kind_size(c.format);
                    let multi = numeric && c.format.regs().map(|n| n > 1).unwrap_or(true);
                    let num_val = numeric && !matches!(kind, Kind::Text | Kind::Hex);
                    // the background is painted in each cell (columns are separated by a small gap)
                    let changed = o.changed.get(&i);
                    let selected = o.selected.contains(&i);
                    let paint = |ui: &mut egui::Ui, first: bool| paint_row_tint(ui, changed.is_some(), selected, tint, first);
                    for col in &cols {
                        row.col(|ui| {
                            paint(ui, *col == Col::Status);
                            match col {
                                Col::Status => {
                                    // selection box, drag handle and read status
                                    ui.add_space(4.0);
                                    let mut on = selected;
                                    if ui.gel_check(&mut on, "").changed() {
                                        out.check = Some((i, ui.input(|x| x.modifiers.shift)));
                                    }
                                    let hid = ui.make_persistent_id(("drag", dev_id, i));
                                    if o.sort.is_none() {
                                        ui.dnd_drag_source(hid, i, |ui| {
                                            ui.label(RichText::new("⠿").color(grey())).on_hover_text(lang.pick("Glisser pour déplacer la ligne", "Drag to move the row"));
                                        });
                                    } else {
                                        ui.label(RichText::new("⠿").color(grey().gamma_multiply(0.35))).on_hover_text(lang.pick("Retire le tri pour déplacer les lignes", "Remove the sort to move rows"));
                                    }
                                    match r {
                                        Some(r) if r.ok => {
                                            crate::style::status_icon(ui, "✔", green());
                                        }
                                        Some(r) => {
                                            crate::style::status_icon(ui, "✘", red()).on_hover_text(&r.detail);
                                        }
                                        None => {
                                            ui.label(RichText::new("·").color(grey()));
                                        }
                                    };
                                }
                                Col::Name => {
                                    ui.add(egui::TextEdit::singleline(&mut c.name).desired_width(f32::INFINITY));
                                }
                                Col::Zone => {
                                    egui::ComboBox::from_id_salt(("zone", dev_id, i)).selected_text(zone_label(&c.zone)).width(ui.available_width() - 6.0).show_ui(ui, |ui| {
                                        for z in ["holding", "input", "coil", "discrete"] {
                                            ui.choice_value(&mut c.zone, z.to_string(), zone_label(z));
                                        }
                                    });
                                }
                                Col::Addr => address_cell(ui, c, dev_id, i, o.addr_mode, base, lang),
                                Col::Bit => bit_cell(ui, c, dev_id, i, lang),
                                Col::Kind => {
                                    ui.add_enabled_ui(numeric, |ui| {
                                        egui::ComboBox::from_id_salt(("kind", dev_id, i)).selected_text(kind_label(kind, lang)).width(ui.available_width() - 6.0).show_ui(ui, |ui| {
                                            for k in [Kind::Unsigned, Kind::Signed, Kind::Float, Kind::Text, Kind::Hex] {
                                                if ui.choice_label(k == kind, kind_label(k, lang)).clicked() {
                                                    c.format = with_kind(c.format, k);
                                                }
                                            }
                                        });
                                    });
                                }
                                Col::Size => match kind {
                                    Kind::Text | Kind::Hex => {
                                        let mut cnt = c.count.unwrap_or(1);
                                        if ui.add_enabled(numeric, egui::DragValue::new(&mut cnt).range(1..=125).suffix(" reg.")).changed() {
                                            c.count = Some(cnt);
                                        }
                                    }
                                    _ => {
                                        ui.add_enabled_ui(numeric, |ui| {
                                            egui::ComboBox::from_id_salt(("size", dev_id, i)).selected_text(size_label(size, lang)).width(ui.available_width() - 6.0).show_ui(ui, |ui| {
                                                for s in [Size::B8Hi, Size::B8Lo, Size::B16, Size::B32, Size::B64] {
                                                    // impossible combination (8/16-bit float): greyed out
                                                    let ok = make_format(kind, s).is_some();
                                                    ui.add_enabled_ui(ok, |ui| {
                                                        if ui.choice_label(s == size, size_label(s, lang)).clicked() {
                                                            if let Some(f) = make_format(kind, s) {
                                                                c.format = f;
                                                            }
                                                        }
                                                    });
                                                }
                                            });
                                        });
                                    }
                                },
                                Col::Order => {
                                    ui.add_enabled_ui(multi, |ui| {
                                        egui::ComboBox::from_id_salt(("ord", dev_id, i)).selected_text(format!("{:?}", c.order).to_uppercase()).width(ui.available_width() - 6.0).show_ui(ui, |ui| {
                                            for ob in ByteOrder::ALL {
                                                ui.choice_value(&mut c.order, ob, ob.label());
                                            }
                                        });
                                    });
                                }
                                Col::Coef => {
                                    ui.add_enabled(num_val, egui::DragValue::new(&mut c.scale).speed(0.01));
                                }
                                Col::Offset => {
                                    ui.add_enabled(num_val, egui::DragValue::new(&mut c.offset).speed(0.01));
                                }
                                Col::Group => {
                                    let shown = if c.group.is_empty() { lang.pick("(aucun)", "(none)").to_string() } else { c.group.clone() };
                                    egui::ComboBox::from_id_salt(("grp", dev_id, i)).selected_text(shown).width(ui.available_width() - 6.0).show_ui(ui, |ui| {
                                        if ui.choice_label(c.group.is_empty(), lang.pick("(aucun)", "(none)")).clicked() {
                                            c.group.clear();
                                        }
                                        for g in &groups {
                                            let gc = Color32::from_rgb(g.color[0], g.color[1], g.color[2]);
                                            if ui.choice_label(c.group == g.name, RichText::new(format!("● {}", g.name)).color(gc)).clicked() {
                                                c.group = g.name.clone();
                                            }
                                        }
                                    });
                                }
                                Col::Value => {
                                    // row shown as bits (digital I/O in a register): strip of boxes
                                    let armed = o.write_on && regbee::write::writable(c).is_ok();
                                    let strip = r.filter(|r| r.ok && c.bits && c.single_bit().is_none()).and_then(|r| regbee::conv::logical_from_regs(&r.raw, c.format, c.order).map(|l| (l, regbee::conv::int_layout(c.format).map(|x| x.0).unwrap_or(16)))).filter(|(_, b)| *b <= 32);
                                    if let Some((l, b)) = strip {
                                        let (resp, bit) = crate::bits::strip(ui, l, b, armed);
                                        // the whole word, not just one bit
                                        if armed && pencil(ui).on_hover_text(lang.pick("Écrire la valeur entière", "Write the whole value")).clicked() {
                                            out.write_row = Some(i);
                                        }
                                        if let Some(n) = bit {
                                            out.set_bit = Some((i, Some(n), l >> n & 1 == 0));
                                        } else if resp.clicked() && !armed {
                                            out.open_raw = Some(i);
                                        }
                                    } else if let (Some(n), Some(r)) = (c.single_bit(), r.filter(|r| r.ok)) {
                                        let on = r.value.as_deref() == Some("1");
                                        let (color, mark) = if on { (green(), "● 1") } else { (grey(), "○ 0") };
                                        let tip = format!("Bit {n} · {}", if armed { lang.pick("cliquer pour le basculer", "click to toggle it") } else { lang.pick("cliquer pour voir tout le registre", "click to see the whole register") });
                                        let text = RichText::new(mark).strong().size(15.0).color(color);
                                        let resp = if armed { editable(ui, text) } else { ui.add(egui::Label::new(text).sense(egui::Sense::click())) };
                                        if resp.on_hover_text(tip).clicked() {
                                            if armed {
                                                out.set_bit = Some((i, None, !on));
                                            } else {
                                                out.open_raw = Some(i);
                                            }
                                        }
                                    } else if let Some(r) = r.filter(|r| r.ok && armed && c.zone == "coil") {
                                        let on = r.value.as_deref() == Some("1") || r.raw.first() == Some(&1);
                                        let (color, mark) = if on { (green(), "● 1") } else { (grey(), "○ 0") };
                                        if editable(ui, RichText::new(mark).strong().size(15.0).color(color)).on_hover_text(lang.pick("Cliquer pour basculer cette bobine", "Click to toggle this coil")).clicked() {
                                            out.set_bit = Some((i, None, !on));
                                        }
                                    } else {
                                        let (text, color) = match r {
                                            Some(r) if r.ok => (r.value.clone().unwrap_or_else(|| lang.pick("lisible", "readable").into()), green()),
                                            Some(r) => (r.value.clone().unwrap_or_else(|| "—".into()), red()),
                                            None => ("—".to_string(), grey()),
                                        };
                                        let text = RichText::new(text).color(color);
                                        let text = if r.is_some() { text.strong().size(15.0) } else { text };
                                        // writing enabled: the value itself is the button, read or not
                                        if armed {
                                            if editable(ui, text).on_hover_text(lang.pick("Cliquer pour écrire une valeur", "Click to write a value")).clicked() {
                                                out.write_row = Some(i);
                                            }
                                        } else {
                                            ui.label(text);
                                        }
                                    }
                                    if let Some(b) = changed {
                                        ui.label(RichText::new(format!("{} {b}", lang.pick("avant :", "before:"))).small().color(orange()));
                                    }
                                }
                                Col::Unit => {
                                    ui.add(egui::TextEdit::singleline(&mut c.unit).desired_width(f32::INFINITY));
                                }
                                Col::Trend => {
                                    if !plottable(c) {
                                        ui.label(RichText::new("—").color(grey())).on_hover_text(lang.pick("Pas de courbe pour un texte, un hexa ou un mot affiché avec tous ses bits", "No curve for text, hex or a word shown as all its bits"));
                                    } else if let Some(q) = o.history.and_then(|h| h.get(&Key::of(c))) {
                                        if crate::trend::sparkline(ui, q, lang).clicked() {
                                            out.open_trend = Some(i);
                                        }
                                    } else {
                                        ui.label(RichText::new("·").color(grey()));
                                    }
                                }
                                Col::Raw => {
                                    let raw = r.map(|r| r.raw.iter().map(|w| format!("{w:04X}")).collect::<Vec<_>>().join(" ")).unwrap_or_default();
                                    if raw.is_empty() {
                                        ui.label("");
                                    } else {
                                        let tip = lang.pick("Cliquer pour voir toutes les interprétations de ces registres", "Click to see every interpretation of these registers");
                                        let resp = ui.add(egui::Label::new(RichText::new(raw).monospace().color(crate::style::pal().accent).underline()).sense(egui::Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tip);
                                        if resp.clicked() {
                                            out.open_raw = Some(i);
                                        }
                                    }
                                }
                            }
                        });
                    }
                    // drag and drop: insertion mark on the target row, move on release
                    let rr = row.response();
                    if rr.clicked() {
                        let m = rr.ctx.input(|x| x.modifiers);
                        out.click = Some((i, m.shift, m.command));
                    }
                    if let Some(from) = rr.dnd_release_payload::<usize>().filter(|_| o.sort.is_none()) {
                        out.moved = Some((*from, i));
                    } else if rr.dnd_hover_payload::<usize>().is_some() {
                        let y = rr.rect.top();
                        painter.hline(rr.rect.x_range(), y, egui::Stroke::new(2.5, accent));
                    }
                });
            });
        offset_y = res.state.clamped_offset().y;
    });

    if act_w > 0.0 {
        // Actions column: same row height, vertical offset copied from the table on the left.
        rui.scope(|ui| {
            TableBuilder::new(ui)
                .id_salt(("regbee-actions", dev_id))
                .striped(true)
                .auto_shrink([false, false])
                .vertical_scroll_offset(offset_y)
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .cell_layout(egui::Layout::centered_and_justified(egui::Direction::LeftToRight))
                .column(Column::exact(act_w - 2.0))
                .header(HEAD_H, |mut h| {
                    h.col(|ui| {
                        ui.label(RichText::new("☆").color(grey())).on_hover_text(lang.pick("Comparer (colonne fixe)", "Compare (fixed column)"));
                    });
                })
                .body(|body| {
                    body.rows(ROW_H, o.lines.len(), |mut row| {
                        let i = match &o.lines[row.index()] {
                            Line::Row(i) => *i,
                            Line::Header { group, .. } => {
                                let color = groups.iter().find(|g| &g.name == group).map(|g| Color32::from_rgb(g.color[0], g.color[1], g.color[2]));
                                row.col(|ui| paint_row_tint(ui, false, false, color.or(Some(grey())), false));
                                return;
                            }
                        };
                        // same tint as the rest of the row (group, changed value)
                        let tint = group_color_fn(&groups, &dev.table[i]);
                        let changed = o.changed.contains_key(&i);
                        let selected = o.selected.contains(&i);
                        row.col(|ui| {
                            paint_row_tint(ui, changed, selected, tint, false);
                            let on = o.pinned.get(i).copied().unwrap_or(false);
                            let tip = if on { lang.pick("Retirer de la comparaison", "Remove from the comparison") } else { lang.pick("Ajouter à la comparaison (avec d'autres lignes, même d'autres appareils)", "Add to the comparison (with other rows, even from other devices)") };
                            let star = if on { RichText::new("★").color(orange()) } else { RichText::new("☆").color(grey()) };
                            if ui.gel_small(star).on_hover_text(tip).clicked() {
                                out.toggle_pin = Some(i);
                            }
                        });
                    });
                });
        });
    }
    // frame over the content: nothing spills over the border
    ui.painter().rect_stroke(frame, 0.0, egui::Stroke::new(1.0, pal.frame), egui::StrokeKind::Inside);
    out
}

/// A small pencil, drawn: no font needed.
fn pencil(ui: &mut egui::Ui) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::click());
    let at = |x: f32, y: f32| pos2(rect.left() + x * 14.0 / 24.0, rect.top() + y * 14.0 / 24.0);
    let stroke = egui::Stroke::new(1.4, red());
    ui.painter().add(egui::Shape::closed_line(vec![at(4.0, 20.0), at(8.0, 19.0), at(19.0, 8.0), at(16.0, 5.0), at(5.0, 16.0)], stroke));
    ui.painter().line_segment([at(14.0, 7.0), at(17.0, 10.0)], stroke);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A value that a click writes: dashed red underline, framed with a pencil under the pointer.
fn editable(ui: &mut egui::Ui, text: RichText) -> egui::Response {
    let resp = ui.add(egui::Label::new(text).selectable(false).sense(egui::Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand);
    let r = resp.rect.expand2(egui::vec2(3.0, 1.0));
    let stroke = egui::Stroke::new(1.3, red());
    if resp.hovered() {
        ui.painter().rect_stroke(r, 5.0, stroke, egui::StrokeKind::Outside);
        pencil(ui);
    } else {
        ui.painter().extend(egui::Shape::dashed_line(&[pos2(resp.rect.left(), r.bottom()), pos2(resp.rect.right(), r.bottom())], stroke, 3.0, 2.5));
    }
    resp
}

/// Cell background from the row state: pale orange if the value just changed, otherwise the group
/// tint (with a solid bar in the group colour on the first cell).
fn paint_row_tint(ui: &egui::Ui, changed: bool, selected: bool, group: Option<Color32>, first: bool) {
    let rect = ui.max_rect().expand2(egui::vec2(4.0, 1.0));
    if selected {
        let a = crate::style::pal().accent;
        ui.painter().rect_filled(rect, 0.0, Color32::from_rgba_unmultiplied(a.r(), a.g(), a.b(), 55));
    }
    if changed {
        ui.painter().rect_filled(rect, 0.0, Color32::from_rgba_unmultiplied(245, 158, 11, 60));
    }
    if let Some(col) = group {
        ui.painter().rect_filled(rect, 0.0, Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), 38));
        if first {
            ui.painter().rect_filled(Rect::from_min_size(rect.min, egui::vec2(4.0, rect.height())), 0.0, col);
        }
    }
}

fn group_color_fn(groups: &[Group], c: &Check) -> Option<Color32> {
    if c.group.is_empty() {
        return None;
    }
    groups.iter().find(|g| g.name == c.group).map(|g| Color32::from_rgb(g.color[0], g.color[1], g.color[2]))
}

/// Address entry: the typed text is kept while the cell has focus.
fn address_cell(ui: &mut egui::Ui, c: &mut Check, dev_id: u64, i: usize, mode: AddrMode, base: u8, lang: Lang) {
    let eid = ui.make_persistent_id(("addr", dev_id, i));
    // In "Auto", each row keeps the style it was typed in (decimal by default).
    let eff = if mode == AddrMode::Auto { if c.addr_style == AddrMode::Auto { AddrMode::Decimal } else { c.addr_style } } else { mode };
    let shown = format_address(&c.zone, c.address, eff, base);
    let focused = ui.memory(|m| m.has_focus(eid));
    let mut text: String = if focused { ui.data(|d| d.get_temp::<String>(eid)).unwrap_or_else(|| shown.clone()) } else { shown };
    let parsed = parse_address(&text, mode, &c.zone, base);
    let bad = parsed.is_err() && focused;
    let resp = ui.add(egui::TextEdit::singleline(&mut text).id(eid).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY).text_color_opt(if bad { Some(red()) } else { None }));
    let hint = lang.pick(
        "Auto : 0x… = hexadécimal, 40001 = Modicon, sinon décimal. Le mode se change dans Affichage.",
        "Auto: 0x… = hexadecimal, 40001 = Modicon, otherwise decimal. Change the mode in View.",
    );
    resp.clone().on_hover_text(hint);
    if resp.has_focus() || resp.changed() {
        ui.data_mut(|d| d.insert_temp(eid, text.clone()));
    }
    if resp.changed() {
        if let Ok((z, a)) = parse_address(&text, mode, &c.zone, base) {
            c.zone = z;
            c.address = a;
            if mode == AddrMode::Auto {
                c.addr_style = AddrMode::detect(&text);
            }
        }
    }
}

// ------------------------------------------------------------------ groups

/// Group editor (name + colour). Renames and deletions are applied to the rows.
pub fn groups_editor(ui: &mut egui::Ui, dev: &mut Device, lang: Lang) {
    let mut del = None;
    let mut renames: Vec<(String, String)> = vec![];
    let names: Vec<String> = dev.groups.iter().map(|g| g.name.clone()).collect();
    // Colours: a palette opens under the group (egui's colour picker is a popup, and opening a
    // popup closes the menu this editor is in)
    let palette_id = ui.make_persistent_id("group_palette");
    let mut palette: Option<usize> = ui.data(|d| d.get_temp(palette_id));
    for (i, g) in dev.groups.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            if swatch(ui, g.color, palette == Some(i)).on_hover_text(lang.pick("Couleur", "Colour")).clicked() {
                palette = if palette == Some(i) { None } else { Some(i) };
            }
            // The field edits a copy: an empty name (it means "no group" for a row) or a name
            // already used is never applied, the rows keep the last valid name.
            let id = ui.make_persistent_id(("group_name", i));
            let mut text = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| g.name.clone());
            let valid = |t: &str| !t.trim().is_empty() && !names.iter().enumerate().any(|(j, n)| j != i && n == t);
            let bad = !valid(&text);
            let resp = ui.add(egui::TextEdit::singleline(&mut text).desired_width(140.0).text_color_opt(bad.then(red)));
            if resp.changed() && valid(&text) && text != g.name {
                renames.push((g.name.clone(), text.clone()));
                g.name = text.clone();
            }
            if resp.has_focus() {
                ui.data_mut(|d| d.insert_temp(id, text));
            } else {
                ui.data_mut(|d| d.remove::<String>(id));
            }
            if ui.gel_small("×").clicked() {
                del = Some(i);
            }
        });
        if palette == Some(i) {
            ui.horizontal(|ui| {
                for c in GROUP_COLORS {
                    if swatch(ui, c, c == g.color).clicked() {
                        g.color = c;
                        palette = None;
                    }
                }
            });
        }
    }
    if del.is_some() {
        palette = None;
    }
    ui.data_mut(|d| match palette {
        Some(i) => {
            d.insert_temp(palette_id, i);
        }
        None => d.remove::<usize>(palette_id),
    });
    for (old, new) in renames {
        for c in dev.table.iter_mut().filter(|c| c.group == old) {
            c.group = new.clone();
        }
    }
    if let Some(i) = del {
        let g = dev.groups.remove(i);
        for c in dev.table.iter_mut().filter(|c| c.group == g.name) {
            c.group.clear();
        }
    }
    if ui.gel(lang.pick("+ Ajouter un groupe", "+ Add a group")).clicked() {
        let n = dev.groups.len();
        let mut name = format!("{} {}", lang.pick("Groupe", "Group"), n + 1);
        while dev.groups.iter().any(|g| g.name == name) {
            name.push('+');
        }
        dev.groups.push(Group { name, color: GROUP_COLORS[n % GROUP_COLORS.len()] });
    }
}

/// Colour swatch you can click; `on` frames it (current colour, or its palette is open).
fn swatch(ui: &mut egui::Ui, rgb: [u8; 3], on: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(22.0, 16.0), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let v = ui.visuals();
        let stroke = if on || resp.hovered() { egui::Stroke::new(2.0, v.strong_text_color()) } else { egui::Stroke::new(1.0, v.widgets.noninteractive.bg_stroke.color) };
        ui.painter().rect(rect, 3.0, Color32::from_rgb(rgb[0], rgb[1], rgb[2]), stroke, egui::StrokeKind::Inside);
    }
    resp
}
