//! Aqua-style widgets: glossy "gel" buttons, gel check boxes and radio buttons, gradient selection
//! bar, animated gel progress bar, gradient toolbars.
//!
//! egui only paints flat widgets: the gel effects are drawn here, behind the text of egui's widgets
//! (text, size and clicks stay egui's). Menus and combo boxes keep egui's widgets (a menu entry is
//! not a gel button).

use eframe::egui::{self, pos2, vec2, Color32, CornerRadius, IntoAtoms, Mesh, Rect, Response, Sense, Shape, Stroke, StrokeKind, TextStyle, Ui, Widget, WidgetText};

const WHITE: Color32 = Color32::WHITE;
const BLACK: Color32 = Color32::BLACK;

/// A vertical gradient: segments (start, colour, end, colour), positions from 0 (top) to 1 (bottom).
/// Two touching segments with different colours give the sharp edge of the gel highlight.
type Segs = [(f32, Color32, f32, Color32)];

/// Rounded rectangle filled with a vertical gradient, cut into one-pixel bands (egui has no
/// gradients: the mesh carries one colour per vertex).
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

/// Look of a gel: gradient and border.
#[derive(Clone, Copy)]
pub struct Look {
    pub top: (Color32, Color32),
    pub bottom: (Color32, Color32),
    pub border: Color32,
}

impl Look {
    /// Tinted gel from a base colour: light highlight at the top, full colour below the edge, glow
    /// at the bottom.
    pub fn tinted(base: Color32) -> Self {
        Self {
            top: (base.lerp_to_gamma(WHITE, 0.70), base.lerp_to_gamma(WHITE, 0.30)),
            // softened highlight edge: too sharp, it strikes through the text
            bottom: (base.lerp_to_gamma(WHITE, 0.12), base.lerp_to_gamma(WHITE, 0.55)),
            border: base.lerp_to_gamma(BLACK, 0.40),
        }
    }

    /// Deeper tinted gel for white text (green, red, orange, accent buttons): the highlight stays
    /// visible without washing out the top of the button.
    pub fn vivid(base: Color32) -> Self {
        Self {
            top: (base.lerp_to_gamma(WHITE, 0.42), base.lerp_to_gamma(WHITE, 0.14)),
            bottom: (base.lerp_to_gamma(BLACK, 0.04), base.lerp_to_gamma(WHITE, 0.28)),
            border: base.lerp_to_gamma(BLACK, 0.45),
        }
    }

    /// Neutral gel of ordinary buttons (white in Aqua, steel grey in Graphite).
    pub fn white() -> Self {
        let p = super::style::pal();
        Self { top: p.gel_top, bottom: p.gel_bottom, border: p.gel_border }
    }

    /// Pressed button: everything gets darker.
    pub fn pressed(self) -> Self {
        let d = |c: Color32| c.lerp_to_gamma(BLACK, 0.16);
        Self { top: (d(self.top.0), d(self.top.1)), bottom: (d(self.bottom.0), d(self.bottom.1)), border: self.border.lerp_to_gamma(BLACK, 0.15) }
    }

    fn segs(&self) -> [(f32, Color32, f32, Color32); 2] {
        // edge slightly above the middle, so less of it runs under the text
        [(0.0, self.top.0, 0.45, self.top.1), (0.45, self.bottom.0, 1.0, self.bottom.1)]
    }
}

/// Paints a gel: light drop shadow, gradient, border. The shine comes from the gradient itself
/// (lighter top half), with no extra highlight stroke.
pub fn gel_shapes(rect: Rect, radius: f32, look: Look) -> Vec<Shape> {
    let cr = CornerRadius::same(radius.round().clamp(0.0, 255.0) as u8);
    vec![
        Shape::rect_filled(rect.translate(vec2(0.0, 1.0)), cr, Color32::from_black_alpha(26)),
        Shape::mesh(gradient_mesh(rect, radius, &look.segs())),
        // the border, anti-aliased by egui, also hides the jagged mesh edge
        Shape::rect_stroke(rect, cr, Stroke::new(1.0, look.border), StrokeKind::Inside),
    ]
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

/// Coloured gel bead (status dot) centred on `c`, diameter `d`.
pub fn bead_shapes(c: egui::Pos2, d: f32, color: Color32) -> Vec<Shape> {
    let r = d / 2.0;
    let rect = Rect::from_center_size(c, vec2(d, d));
    // body: darker at the top, light glow at the bottom, like a drop lit from above
    let segs = [(0.0, color.lerp_to_gamma(BLACK, 0.18), 0.55, color), (0.55, color, 1.0, color.lerp_to_gamma(WHITE, 0.45))];
    vec![
        Shape::circle_filled(c + vec2(0.0, 0.7), r, Color32::from_black_alpha(45)),
        Shape::mesh(gradient_mesh(rect, r, &segs)),
        gloss(Rect::from_center_size(pos2(c.x, c.y - r * 0.42), vec2(d * 0.66, d * 0.42)), 235),
        Shape::circle_stroke(c, r - 0.5, Stroke::new(1.0, color.lerp_to_gamma(BLACK, 0.45))),
    ]
}

/// Status dot: small gel bead in the status colour.
pub fn dot(ui: &mut Ui, color: Color32, d: f32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(d + 2.0, d + 2.0), Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter().extend(bead_shapes(rect.center(), d, color));
    }
    resp
}

/// Status pill: gel capsule in the status colour, white text.
pub fn pill(ui: &mut Ui, text: &str, color: Color32) -> Response {
    let font = egui::FontId::new(12.0, super::style::semibold());
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, WHITE);
    let h = (galley.size().y + 6.0).max(20.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(galley.size().x + 22.0, h), Sense::hover());
    if ui.is_rect_visible(rect) {
        // in dark mode the text colours are light: darken the gel so the white stays readable
        let base = if super::style::pal().dark { color.lerp_to_gamma(BLACK, 0.30) } else { color };
        ui.painter().extend(gel_shapes(rect.shrink2(vec2(0.0, 0.5)), h / 2.0, Look::vivid(base)));
        ui.painter().galley(rect.center() - galley.size() / 2.0, galley, WHITE);
    }
    resp
}

/// Small round close button (delete a device): grey bead, red with the cross on hover.
pub fn close_button(ui: &mut Ui) -> Response {
    let d = 14.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(d + 2.0, d + 2.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let pal = super::style::pal();
        let hot = resp.hovered() || resp.has_focus();
        let mut base = if hot { pal.gel_stop } else if pal.dark { rgb(0x6A6D73) } else { rgb(0xB9BCC2) };
        if resp.is_pointer_button_down_on() {
            base = base.lerp_to_gamma(BLACK, 0.2);
        }
        let c = rect.center();
        let p = ui.painter();
        p.extend(bead_shapes(c, d, base));
        let k = d * 0.2;
        let ink = if hot { base.lerp_to_gamma(BLACK, 0.65) } else { base.lerp_to_gamma(BLACK, 0.45) };
        let st = Stroke::new(1.6, ink);
        p.line_segment([c + vec2(-k, -k), c + vec2(k, k)], st);
        p.line_segment([c + vec2(k, -k), c + vec2(-k, k)], st);
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
    }
    resp
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

/// Theme accent colour (Aqua blue or Graphite steel).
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

/// Inside a menu or a combo box: keep egui's widgets.
fn plain(ui: &Ui) -> bool {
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
        let min = vec2(min_size.x.max(h * 2.0), min_size.y.max(h));
        let b = Self::egui_button(atoms, small, min, shortcut).fill(Color32::TRANSPARENT).stroke(Stroke::NONE);
        // a palette text colour asked as fill: use the matching gel
        let base = fill.filter(|c| c.a() > 0).map(gel_color);
        // a pill needs more side padding than a rectangle
        let resp = ui
            .scope(|ui| {
                ui.spacing_mut().button_padding.x = if small { 9.0 } else { 13.0 };
                if base.is_some() {
                    // white text on coloured gels (unless the caller set a colour)
                    ui.visuals_mut().override_text_color = Some(WHITE);
                }
                ui.add(b)
            })
            .inner;
        if ui.is_rect_visible(resp.rect) {
            let mut look = base.map(Look::vivid).unwrap_or_else(Look::white);
            if resp.is_pointer_button_down_on() {
                look = look.pressed();
            } else if resp.hovered() && base.is_none() {
                look.border = accent().lerp_to_gamma(BLACK, 0.25);
            }
            let rect = resp.rect.shrink2(vec2(0.0, 0.5));
            ui.painter().set(slot, Shape::Vec(gel_shapes(rect, rect.height() / 2.0, look)));
        }
        resp
    }
}

// ---------------------------------------------------------------- selection (bar)

/// Selectable item: blue gradient bar and white text when selected (sidebar lists, tabs,
/// exclusive choices), in place of `selectable_label`.
pub fn choice<'a>(ui: &mut Ui, selected: bool, atoms: impl IntoAtoms<'a>) -> Response {
    if plain(ui) {
        return ui.selectable_label(selected, atoms);
    }
    let slot = ui.painter().add(Shape::Noop);
    let resp = ui
        .scope(|ui| {
            if selected {
                ui.visuals_mut().override_text_color = Some(WHITE);
            }
            ui.add(egui::Button::new(atoms).fill(Color32::TRANSPARENT).stroke(Stroke::NONE))
        })
        .inner;
    if ui.is_rect_visible(resp.rect) {
        let rect = resp.rect;
        let a = accent();
        let shapes = if selected {
            let segs = [(0.0, a.lerp_to_gamma(WHITE, 0.30), 1.0, a.lerp_to_gamma(BLACK, 0.06))];
            vec![
                Shape::mesh(gradient_mesh(rect, 4.0, &segs)),
                Shape::rect_stroke(rect, CornerRadius::same(4), Stroke::new(1.0, a.lerp_to_gamma(BLACK, 0.25)), StrokeKind::Inside),
            ]
        } else if resp.hovered() {
            vec![Shape::rect_filled(rect, CornerRadius::same(4), super::style::pal().sel)]
        } else {
            Vec::new()
        };
        ui.painter().set(slot, Shape::Vec(shapes));
    }
    resp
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
        let mut look = if on { Look::tinted(accent()) } else { Look::white() };
        if resp.is_pointer_button_down_on() {
            look = look.pressed();
        } else if resp.hovered() && !on {
            look.border = accent().lerp_to_gamma(BLACK, 0.25);
        }
        let p = ui.painter();
        p.extend(gel_shapes(b, if round { s / 2.0 } else { 3.5 }, look));
        if on {
            let mark = super::style::pal().mark;
            if round {
                p.circle_filled(b.center(), 3.2, mark);
            } else {
                let at = |x: f32, y: f32| pos2(b.left() + x * s, b.top() + y * s);
                p.add(Shape::line(vec![at(0.24, 0.52), at(0.44, 0.74), at(0.80, 0.26)], Stroke::new(2.2, mark)));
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
    if plain(ui) {
        return ui.checkbox(value, text);
    }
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
    let (t0, t1, tb) = pal.track;
    let track = Look { top: (t0, t0.lerp_to_gamma(t1, 0.5)), bottom: (t0.lerp_to_gamma(t1, 0.7), t1), border: tb };
    p.extend(gel_shapes(rect, h / 2.0, track));
    let mut filled: Option<Rect> = None;
    if f > 0.0 {
        let fill = Rect::from_min_max(rect.min, pos2(rect.left() + (rect.width() * f).max(h), rect.bottom()));
        p.extend(gel_shapes(fill, h / 2.0, Look::tinted(accent())));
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
        p.with_clip_rect(fill.intersect(p.clip_rect())).text(at, egui::Align2::CENTER_CENTER, &txt, font, WHITE);
    }
    resp
}

// ---------------------------------------------------------------- backgrounds

/// Gradient background of a toolbar (menu bar, status bar) over the whole panel. Call it first in
/// the panel content.
pub fn toolbar_bg(ui: &Ui, top_to_bottom: bool) {
    let rect = ui.clip_rect();
    let (a, b, line) = super::style::pal().chrome;
    let (c0, c1) = if top_to_bottom { (a, b) } else { (b.lerp_to_gamma(a, 0.4), a) };
    let segs = [(0.0, c0, 1.0, c1)];
    ui.painter().add(Shape::mesh(gradient_mesh(rect, 0.0, &segs)));
    let edge = if top_to_bottom { rect.bottom() - 0.5 } else { rect.top() + 0.5 };
    ui.painter().hline(rect.x_range(), edge, Stroke::new(1.0, line));
}

/// Gel button that opens a menu; `config: None` keeps egui's menu settings.
fn menu<'a, R>(ui: &mut Ui, atoms: impl IntoAtoms<'a>, config: Option<egui::containers::menu::MenuConfig>, add: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<Option<R>> {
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
            look.border = accent().lerp_to_gamma(BLACK, 0.25);
        }
        let rect = resp.rect.shrink2(vec2(0.0, 0.5));
        ui.painter().set(slot, Shape::Vec(gel_shapes(rect, rect.height() / 2.0, look)));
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
        menu(self, atoms, Some(config), add)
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
