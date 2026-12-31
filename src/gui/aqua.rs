//! Regbee's widgets: buttons, check boxes, choices, progress bar, status cells, following the
//! shapes of the system (see `style::Pal`).
//!
//! They keep the names of the former glossy "Aqua" widgets (`Gel`, `gel_…`), so that fixes made
//! on the 0.3 series still merge. Menus and combo boxes keep egui's widgets.

use eframe::egui::{self, pos2, vec2, Color32, CornerRadius, IntoAtoms, Mesh, Rect, Response, Sense, Shape, Stroke, StrokeKind, TextStyle, Ui, Widget, WidgetText};

const WHITE: Color32 = Color32::WHITE;
const BLACK: Color32 = Color32::BLACK;

/// A vertical gradient: segments (start, colour, end, colour), positions from 0 (top) to 1 (bottom).
/// Two touching segments with different colours give the sharp edge of the gel highlight.
#[allow(dead_code)]
type Segs = [(f32, Color32, f32, Color32)];

/// Rounded rectangle filled with a vertical gradient, cut into one-pixel bands (egui has no
/// gradients: the mesh carries one colour per vertex). Only the icon generator (tools/icons) uses it.
#[allow(dead_code)]
pub fn gradient_mesh(rect: Rect, radius: f32, segs: &Segs) -> Mesh {
    let r = radius.min(rect.height() / 2.0).min(rect.width() / 2.0).max(0.0);
    let h = rect.height();
    // horizontal inset of the rounded corners at height y
    let inset = |y: f32| {
        let d = (y - rect.top()).min(rect.bottom() - y).max(0.0);
        if d >= r {
            0.0
        } else {
            let k = r - d;
            r - (r * r - k * k).max(0.0).sqrt()
        }
    };
    let mut mesh = Mesh::default();
    let mut prev: Option<u32> = None;
    for &(t0, c0, t1, c1) in segs {
        let (y0, y1) = (rect.top() + t0 * h, rect.top() + t1 * h);
        let n = ((y1 - y0).abs().ceil() as usize).clamp(1, 96);
        for i in 0..=n {
            let f = i as f32 / n as f32;
            let y = y0 + (y1 - y0) * f;
            let c = c0.lerp_to_gamma(c1, f);
            let dx = inset(y);
            let a = mesh.vertices.len() as u32;
            mesh.colored_vertex(pos2(rect.left() + dx, y), c);
            mesh.colored_vertex(pos2(rect.right() - dx, y), c);
            if let Some(p) = prev {
                mesh.add_triangle(p, p + 1, a);
                mesh.add_triangle(p + 1, a + 1, a);
            }
            prev = Some(a);
        }
    }
    mesh
}

/// Look of a control: fill and border.
#[derive(Clone, Copy)]
pub struct Look {
    pub fill: Color32,
    pub border: Color32,
}

impl Look {
    /// Coloured control (default button, danger button, bit at 1…).
    pub fn vivid(base: Color32) -> Self {
        Self { fill: base, border: base.lerp_to_gamma(BLACK, 0.12) }
    }

    /// Ordinary button.
    pub fn white() -> Self {
        let p = super::style::pal();
        Self { fill: p.btn, border: p.btn_border }
    }

    pub fn hovered(self) -> Self {
        let p = super::style::pal();
        if self.fill == p.btn {
            Self { fill: p.btn_hover, ..self }
        } else {
            Self { fill: self.fill.lerp_to_gamma(if p.dark { WHITE } else { BLACK }, 0.10), ..self }
        }
    }

    pub fn pressed(self) -> Self {
        Self { fill: self.fill.lerp_to_gamma(BLACK, 0.16), border: self.border }
    }
}

/// Paints a control. On Windows the bottom edge of an ordinary button is a little darker.
pub fn gel_shapes(rect: Rect, radius: f32, look: Look) -> Vec<Shape> {
    let cr = CornerRadius::same(radius.round().clamp(0.0, 255.0) as u8);
    let mut v = vec![Shape::rect_filled(rect, cr, look.fill)];
    if look.border.a() > 0 {
        v.push(Shape::rect_stroke(rect, cr, Stroke::new(1.0, look.border), StrokeKind::Inside));
        let p = super::style::pal();
        if p.os == super::style::Os::Windows && !p.dark && radius > 3.0 {
            v.push(Shape::hline(rect.left() + radius..=rect.right() - radius, rect.bottom() - 0.5, Stroke::new(1.0, look.border.lerp_to_gamma(BLACK, 0.18))));
        }
    }
    v
}

/// A honeycomb cell of the logo, point up, filled with a status colour.
pub fn cell_shape(c: egui::Pos2, d: f32, color: Color32) -> Shape {
    let r = d / 2.0 * 1.08;
    let pts = (0..6).map(|i| (60.0 * i as f32 + 30.0).to_radians()).map(|a| c + vec2(r * a.cos(), r * a.sin())).collect();
    // rounded a little by a stroke of the same colour
    Shape::convex_polygon(pts, color, Stroke::new(1.0, color))
}

/// Oval highlight of a bead or a lens: white ellipse inscribed in `rect`, opaque at the top and
/// fading downwards (`top`: opacity at the top, 0 to 255).
pub fn gloss(rect: Rect, top: u8) -> Shape {
    let (c, rx, ry) = (rect.center(), rect.width() / 2.0, rect.height() / 2.0);
    let alpha = |y: f32| {
        let t = ((y - rect.top()) / rect.height()).clamp(0.0, 1.0);
        Color32::from_white_alpha((top as f32 * (1.0 - t).powf(1.4)) as u8)
    };
    let mut m = Mesh::default();
    m.colored_vertex(c, alpha(c.y));
    let n = 28;
    for i in 0..=n {
        let a = i as f32 / n as f32 * std::f32::consts::TAU;
        let pt = pos2(c.x + rx * a.cos(), c.y + ry * a.sin());
        m.colored_vertex(pt, alpha(pt.y));
        if i > 0 {
            m.add_triangle(0, i as u32, i as u32 + 1);
        }
    }
    Shape::mesh(m)
}

/// Status mark: a honeycomb cell in the status colour.
pub fn dot(ui: &mut Ui, color: Color32, d: f32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(d + 2.0, d + 2.0), Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter().add(cell_shape(rect.center(), d, color));
    }
    resp
}

/// Status label: the text in the status colour, on a pale background.
pub fn pill(ui: &mut Ui, text: &str, color: Color32) -> Response {
    let font = egui::FontId::new(11.5, super::style::semibold());
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, color);
    let (rect, resp) = ui.allocate_exact_size(galley.size() + vec2(14.0, 6.0), Sense::hover());
    if ui.is_rect_visible(rect) {
        let p = super::style::pal();
        ui.painter().rect_filled(rect, CornerRadius::same(p.r), p.surface.lerp_to_gamma(color, 0.14));
        ui.painter().galley(rect.center() - galley.size() / 2.0, galley, color);
    }
    resp
}

/// Small cross (delete a device, close a panel), red under the pointer when it deletes.
pub fn close_button(ui: &mut Ui, deletes: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let pal = super::style::pal();
        let hot = resp.hovered() || resp.has_focus();
        let ink = if !hot { pal.mute } else if deletes { pal.bad } else { pal.ink };
        let (c, p, k) = (rect.center(), ui.painter(), 3.5);
        if hot {
            p.rect_filled(rect, CornerRadius::same(pal.r.min(5)), pal.surface.lerp_to_gamma(ink, 0.14));
        }
        let st = Stroke::new(1.4, ink);
        p.line_segment([c + vec2(-k, -k), c + vec2(k, k)], st);
        p.line_segment([c + vec2(k, -k), c + vec2(-k, k)], st);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Accent colour.
fn accent() -> Color32 {
    super::style::gel_accent()
}

/// Gel colour matching a palette text colour: `fill(red())` gives the red gel, `fill(accent)` the
/// accent gel, and so on. Other colours are kept as they are.
fn gel_color(c: Color32) -> Color32 {
    let p = super::style::pal();
    if c == p.accent {
        p.gel_accent
    } else if c == p.ok {
        p.gel_go
    } else if c == p.bad {
        p.gel_stop
    } else if c == p.warn {
        p.gel_wait
    } else {
        c
    }
}

/// Tag of a small form opened by a button: its controls look like those of a window.
const FORM: &str = "regbee_form";

/// Inside a menu or a combo box: keep egui's widgets.
fn plain(ui: &Ui) -> bool {
    use egui::UiKind;
    // the nearest container decides: a combo box opened from a form is a menu again
    for s in ui.stack().iter() {
        if s.tags().contains(FORM) {
            return false;
        }
        if matches!(s.kind(), Some(UiKind::Popup | UiKind::Menu)) {
            break;
        }
    }
    egui::containers::menu::is_in_menu(ui)
}

// ---------------------------------------------------------------- gel button

/// Gel button, in place of `egui::Button` (same usual settings).
pub struct Gel<'a> {
    atoms: egui::Atoms<'a>,
    small: bool,
    fill: Option<Color32>,
    min_size: egui::Vec2,
    shortcut: Option<egui::Atoms<'a>>,
}

impl<'a> Gel<'a> {
    pub fn new(atoms: impl IntoAtoms<'a>) -> Self {
        Self { atoms: atoms.into_atoms(), small: false, fill: None, min_size: egui::Vec2::ZERO, shortcut: None }
    }
    pub fn small(mut self) -> Self {
        self.small = true;
        self
    }
    /// Gel colour (default button, danger button…). Transparent: white gel.
    pub fn fill(mut self, c: impl Into<Color32>) -> Self {
        self.fill = Some(c.into());
        self
    }
    /// Default button (blue gel, steel in Graphite).
    pub fn primary(mut self) -> Self {
        self.fill = Some(accent());
        self
    }
    /// Start, run, resume: green gel.
    pub fn go(mut self) -> Self {
        self.fill = Some(super::style::pal().gel_go);
        self
    }
    /// Stop, delete, write: red gel.
    pub fn stop(mut self) -> Self {
        self.fill = Some(super::style::pal().gel_stop);
        self
    }
    /// Pause, compare: orange gel.
    pub fn wait(mut self) -> Self {
        self.fill = Some(super::style::pal().gel_wait);
        self
    }
    pub fn min_size(mut self, s: egui::Vec2) -> Self {
        self.min_size = s;
        self
    }
    pub fn shortcut_text(mut self, t: impl IntoAtoms<'a>) -> Self {
        self.shortcut = Some(t.into_atoms());
        self
    }

    fn egui_button(atoms: egui::Atoms<'a>, small: bool, min: egui::Vec2, shortcut: Option<egui::Atoms<'a>>) -> egui::Button<'a> {
        let mut b = egui::Button::new(atoms).min_size(min).wrap_mode(egui::TextWrapMode::Extend);
        if small {
            b = b.small();
        }
        if let Some(s) = shortcut {
            b = b.shortcut_text(s);
        }
        b
    }
}

impl Widget for Gel<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        let Gel { atoms, small, fill, min_size, shortcut } = self;
        if plain(ui) {
            let mut b = Self::egui_button(atoms, small, min_size, shortcut);
            if let Some(c) = fill.filter(|c| c.a() > 0) {
                b = b.fill(c);
            }
            return ui.add(b);
        }
        // The gel is painted under the text: reserve its place in the paint list, let egui lay out and
        // draw the button (no fill, no border), then fill the reserved place.
        let slot = ui.painter().add(Shape::Noop);
        let h = if small { ui.spacing().interact_size.y - 4.0 } else { ui.spacing().interact_size.y };
        let min = vec2(min_size.x.max(h), min_size.y.max(h));
        let b = Self::egui_button(atoms, small, min, shortcut).fill(Color32::TRANSPARENT).stroke(Stroke::NONE);
        // a palette text colour asked as fill: use the matching gel
        let base = fill.filter(|c| c.a() > 0).map(gel_color);
        // a pill needs more side padding than a rectangle
        let resp = ui
            .scope(|ui| {
                ui.spacing_mut().button_padding.x = if small { 8.0 } else { 11.0 };
                if let Some(c) = base {
                    // text that reads on the colour (unless the caller set one)
                    ui.visuals_mut().override_text_color = Some(super::style::on(c));
                }
                ui.add(b)
            })
            .inner;
        if ui.is_rect_visible(resp.rect) {
            let mut look = base.map(Look::vivid).unwrap_or_else(Look::white);
            if resp.is_pointer_button_down_on() {
                look = look.pressed();
            } else if resp.hovered() {
                look = look.hovered();
            }
            let mut shapes = gel_shapes(resp.rect, super::style::pal().r as f32, look);
            shapes.extend(focus_ring(&resp));
            ui.painter().set(slot, Shape::Vec(shapes));
        }
        resp
    }
}

// ---------------------------------------------------------------- selection (bar)

/// Ring around the control that has the keyboard.
fn focus_ring(resp: &Response) -> Option<Shape> {
    let p = super::style::pal();
    resp.has_focus().then(|| Shape::rect_stroke(resp.rect.expand(2.0), CornerRadius::same(p.r + 2), Stroke::new(2.0, p.accent), StrokeKind::Middle))
}

/// Exclusive choice, in place of `selectable_label`: a button, tinted when it is the current one.
pub fn choice<'a>(ui: &mut Ui, selected: bool, atoms: impl IntoAtoms<'a>) -> Response {
    if plain(ui) {
        return ui.selectable_label(selected, atoms);
    }
    let p = super::style::pal();
    let look = if selected { Look { fill: p.sel, border: p.accent } } else { Look::white() };
    selectable(ui, selected, look, egui::Button::new(atoms))
}

/// Entry of a list of pages: no frame, the list itself shows what it is.
pub fn list_item<'a>(ui: &mut Ui, selected: bool, atoms: impl IntoAtoms<'a>) -> Response {
    let p = super::style::pal();
    let none = Color32::TRANSPARENT;
    selectable(ui, selected, Look { fill: if selected { p.sel } else { none }, border: none }, egui::Button::new(atoms))
}

/// Button over the whole width, text on the left and a note on the right (tools of the sidebar).
pub fn row_button(ui: &mut Ui, selected: bool, text: &str, right: &str) -> Response {
    let p = super::style::pal();
    let look = if selected { Look { fill: p.sel, border: p.accent } } else { Look::white() };
    let b = egui::Button::new(text).right_text(egui::RichText::new(right).small().color(p.mute)).min_size(vec2(ui.available_width(), 0.0));
    selectable(ui, selected, look, b)
}

fn selectable(ui: &mut Ui, selected: bool, look: Look, b: egui::Button) -> Response {
    let p = super::style::pal();
    let slot = ui.painter().add(Shape::Noop);
    let resp = ui
        .scope(|ui| {
            if selected {
                ui.visuals_mut().override_text_color = Some(p.accent);
            }
            ui.add(b.fill(Color32::TRANSPARENT).stroke(Stroke::NONE))
        })
        .inner;
    if ui.is_rect_visible(resp.rect) {
        let mut look = look;
        if !selected && resp.is_pointer_button_down_on() {
            look = Look::white().pressed();
        } else if !selected && resp.hovered() {
            look = Look { fill: Look::white().hovered().fill, ..look };
        }
        let mut shapes = gel_shapes(resp.rect, p.r as f32, look);
        shapes.extend(focus_ring(&resp));
        ui.painter().set(slot, Shape::Vec(shapes));
    }
    resp
}

/// Joined buttons for one choice among a few, always visible: (value, text, explanation). True when
/// the value changed.
pub fn segments<V: PartialEq + Copy>(ui: &mut Ui, current: &mut V, options: &[(V, &str, &str)]) -> bool {
    let p = super::style::pal();
    let slot = ui.painter().add(Shape::Noop);
    let mut changed = false;
    let r = ui.allocate_ui_with_layout(vec2(0.0, ui.spacing().interact_size.y), egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.spacing_mut().button_padding.x = 9.0;
        for (v, text, tip) in options {
            let on = *current == *v;
            let slot = ui.painter().add(Shape::Noop);
            let resp = ui
                .scope(|ui| {
                    if on {
                        ui.visuals_mut().override_text_color = Some(super::style::on(p.gel_accent));
                    }
                    ui.add(egui::Button::new(*text).fill(Color32::TRANSPARENT).stroke(Stroke::NONE).wrap_mode(egui::TextWrapMode::Extend))
                })
                .inner
                .on_hover_text(*tip);
            let mut shapes = Vec::new();
            if on {
                shapes.extend(gel_shapes(resp.rect, p.r as f32, Look::vivid(p.gel_accent)));
            } else if resp.hovered() {
                shapes.push(Shape::rect_filled(resp.rect, CornerRadius::same(p.r), p.btn_hover));
            }
            shapes.extend(focus_ring(&resp));
            ui.painter().set(slot, Shape::Vec(shapes));
            let (enabled, name) = (ui.is_enabled(), text.to_string());
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, enabled, on, &name));
            if resp.clicked() && !on {
                *current = *v;
                changed = true;
            }
        }
    });
    ui.painter().set(slot, Shape::Vec(gel_shapes(r.response.rect, p.r as f32, Look::white())));
    changed
}

// ---------------------------------------------------------------- check boxes and radio buttons

/// Gel check box or radio button: `round` for the radio button.
fn toggle(ui: &mut Ui, on: bool, text: WidgetText, round: bool) -> Response {
    let s = 15.0;
    let gap = ui.spacing().icon_spacing + 2.0;
    let galley = (!text.is_empty()).then(|| text.into_galley(ui, None, (ui.available_width() - s - gap).max(20.0), TextStyle::Button));
    let w = s + galley.as_ref().map_or(0.0, |g| gap + g.size().x);
    let h = ui.spacing().interact_size.y.max(galley.as_ref().map_or(0.0, |g| g.size().y));
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    if ui.is_rect_visible(rect) {
        let b = Rect::from_min_size(pos2(rect.left(), rect.center().y - s / 2.0), vec2(s, s));
        let pal = super::style::pal();
        let mut look = if on { Look::vivid(accent()) } else { Look { fill: pal.surface, border: pal.field_line } };
        if resp.is_pointer_button_down_on() {
            look = look.pressed();
        } else if (resp.hovered() || resp.has_focus()) && !on {
            look.border = pal.accent;
        }
        let p = ui.painter();
        // radius under 3.5 for boxes: no darker bottom edge
        p.extend(gel_shapes(b, if round { s / 2.0 } else { 3.0 }, look));
        if on {
            let mark = pal.on_accent;
            if round {
                p.circle_filled(b.center(), 3.2, mark);
            } else {
                let at = |x: f32, y: f32| pos2(b.left() + x * s, b.top() + y * s);
                p.add(Shape::line(vec![at(0.24, 0.52), at(0.44, 0.74), at(0.78, 0.28)], Stroke::new(1.8, mark)));
            }
        }
        if let Some(g) = galley {
            let pos = pos2(b.right() + gap, rect.center().y - g.size().y / 2.0);
            p.galley(pos, g, ui.visuals().text_color());
        }
    }
    resp
}

/// Gel check box, in place of `ui.checkbox`.
pub fn check(ui: &mut Ui, value: &mut bool, text: impl Into<WidgetText>) -> Response {
    let text = text.into();
    let label = text.text().to_string();
    let mut resp = toggle(ui, *value, text, false);
    if resp.clicked() {
        *value = !*value;
        resp.mark_changed();
    }
    let (enabled, v) = (ui.is_enabled(), *value);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, enabled, v, &label));
    resp
}

/// Gel radio button, in place of `ui.radio_value`.
pub fn radio<V: PartialEq>(ui: &mut Ui, current: &mut V, value: V, text: impl Into<WidgetText>) -> Response {
    let text = text.into();
    if plain(ui) {
        return ui.radio_value(current, value, text);
    }
    let label = text.text().to_string();
    let on = *current == value;
    let mut resp = toggle(ui, on, text, true);
    if resp.clicked() && !on {
        *current = value;
        resp.mark_changed();
    }
    let enabled = ui.is_enabled();
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, enabled, on, &label));
    resp
}

// ---------------------------------------------------------------- progress bar

/// Gel progress bar: recessed track, accent gel fill and, while working, a light sheen sliding
/// from left to right. The percentage is shown in the middle.
pub fn progress(ui: &mut Ui, fraction: f32, animate: bool, width: f32) -> Response {
    let h = 16.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(width, h), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let pal = super::style::pal();
    let f = fraction.clamp(0.0, 1.0);
    let p = ui.painter();
    let cr = CornerRadius::same((h / 2.0) as u8);
    p.rect_filled(rect, cr, pal.track);
    let mut filled: Option<Rect> = None;
    if f > 0.0 {
        let fill = Rect::from_min_max(rect.min, pos2(rect.left() + (rect.width() * f).max(h), rect.bottom()));
        p.rect_filled(fill, cr, accent());
        filled = Some(fill);
        if animate {
            // sheen: lighter vertical band, faded on both sides, running across the fill
            let t = ui.input(|i| i.time) as f32;
            let band = 70.0_f32.min(fill.width());
            let span = fill.width() + band;
            let x = fill.left() - band + (t * 90.0) % span;
            let inner = fill.shrink2(vec2(h / 2.0 - 2.0, 2.0));
            let clip = p.with_clip_rect(inner);
            let (y0, y1) = (inner.top(), inner.bottom());
            let clear = Color32::TRANSPARENT;
            let glow = Color32::from_white_alpha(if pal.dark { 60 } else { 90 });
            let mut m = Mesh::default();
            for (k, (dx, c)) in [(0.0, clear), (band / 2.0, glow), (band, clear)].into_iter().enumerate() {
                m.colored_vertex(pos2(x + dx, y0), c);
                m.colored_vertex(pos2(x + dx, y1), c);
                if k > 0 {
                    let i = (k as u32) * 2;
                    m.add_triangle(i - 2, i - 1, i);
                    m.add_triangle(i - 1, i + 1, i);
                }
            }
            clip.add(Shape::mesh(m));
            ui.ctx().request_repaint();
        }
    }
    // percentage in two colours: white over the fill, dark over the track
    let txt = format!("{:.0}{}", f * 100.0, regbee::prefs::tr(" %", "%"));
    let (at, font) = (rect.center() + vec2(0.0, 0.5), egui::FontId::proportional(11.0));
    let split = filled.map_or(rect.left(), |r| r.right());
    let rest = Rect::from_min_max(pos2(split, rect.top()), rect.max);
    p.with_clip_rect(rest.intersect(p.clip_rect())).text(at, egui::Align2::CENTER_CENTER, &txt, font.clone(), pal.ink);
    if let Some(fill) = filled {
        p.with_clip_rect(fill.intersect(p.clip_rect())).text(at, egui::Align2::CENTER_CENTER, &txt, font, pal.on_accent);
    }
    resp
}

// ---------------------------------------------------------------- backgrounds

/// Background of a toolbar (menu bar, status bar) over the whole panel, with its edge line. Call it
/// first in the panel content.
pub fn toolbar_bg(ui: &Ui, top_to_bottom: bool) {
    let rect = ui.clip_rect();
    let p = super::style::pal();
    ui.painter().rect_filled(rect, 0.0, p.chrome);
    let edge = if top_to_bottom { rect.bottom() - 0.5 } else { rect.top() + 0.5 };
    ui.painter().hline(rect.x_range(), edge, Stroke::new(1.0, p.line));
}

/// Gel button that opens a menu; `config: None` keeps egui's menu settings.
fn menu<'a, R>(ui: &mut Ui, atoms: impl IntoAtoms<'a>, config: Option<egui::containers::menu::MenuConfig>, add: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<Option<R>> {
    // the arrow tells a button that opens something from one that acts at once
    let mut atoms = atoms.into_atoms();
    atoms.push_right(egui::RichText::new("▾").color(super::style::pal().mute));
    use egui::containers::menu::MenuButton;
    let with_config = |b: MenuButton<'a>| match config {
        Some(c) => b.config(c),
        None => b,
    };
    if plain(ui) {
        let (resp, inner) = with_config(MenuButton::new(atoms)).ui(ui, add);
        return egui::InnerResponse::new(inner.map(|i| i.inner), resp);
    }
    let slot = ui.painter().add(Shape::Noop);
    let h = ui.spacing().interact_size.y;
    let b = egui::Button::new(atoms).fill(Color32::TRANSPARENT).stroke(Stroke::NONE).min_size(vec2(h * 2.0, h));
    let (resp, inner) = with_config(MenuButton::from_button(b)).ui(ui, add);
    if ui.is_rect_visible(resp.rect) {
        let open = inner.is_some();
        let mut look = Look::white();
        if open || resp.is_pointer_button_down_on() {
            look = look.pressed();
        } else if resp.hovered() {
            look = look.hovered();
        }
        let mut shapes = gel_shapes(resp.rect, super::style::pal().r as f32, look);
        shapes.extend(focus_ring(&resp));
        ui.painter().set(slot, Shape::Vec(shapes));
    }
    egui::InnerResponse::new(inner.map(|i| i.inner), resp)
}

/// Extension of `egui::Ui`: the same calls as egui, Aqua version.
pub trait AquaUi {
    /// `ui.button`
    fn gel<'a>(&mut self, atoms: impl IntoAtoms<'a>) -> Response;
    /// `ui.small_button`
    fn gel_small<'a>(&mut self, atoms: impl IntoAtoms<'a>) -> Response;
    /// `ui.checkbox`
    fn gel_check(&mut self, value: &mut bool, text: impl Into<WidgetText>) -> Response;
    /// `ui.radio_value`
    fn gel_radio<V: PartialEq>(&mut self, current: &mut V, value: V, text: impl Into<WidgetText>) -> Response;
    /// `ui.selectable_label`
    fn choice_label<'a>(&mut self, selected: bool, atoms: impl IntoAtoms<'a>) -> Response;
    /// `ui.menu_button` outside the menu bar (gel button that opens a menu)
    fn gel_menu<'a, R>(&mut self, atoms: impl IntoAtoms<'a>, add: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<Option<R>>;
    /// Same button for a small form: clicks inside keep it open, a click outside closes it
    fn gel_popover<'a, R>(&mut self, atoms: impl IntoAtoms<'a>, add: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<Option<R>>;
    /// `ui.selectable_value`
    fn choice_value<'a, V: PartialEq>(&mut self, current: &mut V, value: V, atoms: impl IntoAtoms<'a>) -> Response;
}

impl AquaUi for Ui {
    fn gel<'a>(&mut self, atoms: impl IntoAtoms<'a>) -> Response {
        self.add(Gel::new(atoms))
    }
    fn gel_small<'a>(&mut self, atoms: impl IntoAtoms<'a>) -> Response {
        self.add(Gel::new(atoms).small())
    }
    fn gel_check(&mut self, value: &mut bool, text: impl Into<WidgetText>) -> Response {
        check(self, value, text)
    }
    fn gel_radio<V: PartialEq>(&mut self, current: &mut V, value: V, text: impl Into<WidgetText>) -> Response {
        radio(self, current, value, text)
    }
    fn choice_label<'a>(&mut self, selected: bool, atoms: impl IntoAtoms<'a>) -> Response {
        choice(self, selected, atoms)
    }
    fn gel_menu<'a, R>(&mut self, atoms: impl IntoAtoms<'a>, add: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<Option<R>> {
        menu(self, atoms, None, add)
    }
    fn gel_popover<'a, R>(&mut self, atoms: impl IntoAtoms<'a>, add: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<Option<R>> {
        // egui menus close on any click, even in a text field of the menu
        let config = egui::containers::menu::MenuConfig::new().close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
        menu(self, atoms, Some(config), |ui| {
            let form = egui::UiBuilder::new().ui_stack_info(egui::UiStackInfo::default().with_tag(FORM));
            ui.scope_builder(form, |ui| {
                // menus take the frames off buttons and fields: put them back
                let style = ui.ctx().global_style();
                ui.set_style(style);
                add(ui)
            })
            .inner
        })
    }
    fn choice_value<'a, V: PartialEq>(&mut self, current: &mut V, value: V, atoms: impl IntoAtoms<'a>) -> Response {
        let mut resp = choice(self, *current == value, atoms);
        if resp.clicked() && *current != value {
            *current = value;
            resp.mark_changed();
        }
        resp
    }
}
