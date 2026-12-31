//! Window look. The shapes, greys and accent follow the system (macOS, Windows, Linux; light or
//! dark); what stays the same everywhere is Regbee's own: Inter, the logo, and the honeycomb cell
//! used for every status. The widgets are in `aqua.rs`.

use eframe::egui::{self, epaint::Shadow, pos2, vec2, Align2, Color32, CornerRadius, FontData, FontFamily, FontId, Rect, RichText, Stroke, TextStyle, Theme};
use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

/// System whose habits the look follows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Os {
    Mac,
    Windows,
    Linux,
}

/// Colours and shapes in use.
#[derive(Clone, Copy, PartialEq)]
pub struct Pal {
    pub os: Os,
    pub dark: bool,
    pub bg: Color32,
    pub surface: Color32,
    /// Sidebar background (device list).
    pub head: Color32,
    pub line: Color32,
    pub ink: Color32,
    pub mute: Color32,
    /// Accent for text and thin lines (readable on `surface`).
    pub accent: Color32,
    pub on_accent: Color32,
    pub ok: Color32,
    pub warn: Color32,
    pub bad: Color32,
    pub info: Color32,
    pub sel: Color32,
    /// Window background (dialogs, separate windows).
    pub window: Color32,
    /// Alternate list rows.
    pub stripe: Color32,
    /// Menu bar and status bar.
    pub chrome: Color32,
    /// Text field border.
    pub field_line: Color32,
    /// Background of non-interactive elements (separators, frames).
    pub widget_bg: Color32,
    /// Ordinary button: fill, fill under the pointer, border.
    pub btn: Color32,
    pub btn_hover: Color32,
    pub btn_border: Color32,
    /// Track of the progress bar.
    pub track: Color32,
    /// Coloured fills: accent (default button), green (bits at 1), red (stop, danger), orange
    /// (pause, compare).
    pub gel_accent: Color32,
    pub gel_go: Color32,
    pub gel_stop: Color32,
    pub gel_wait: Color32,
    /// Corner radius of buttons and fields, then of panels and cards.
    pub r: u8,
    pub r_card: u8,
    /// Height of buttons and fields.
    pub h: f32,
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

/// Blue of the logo: the accent when the system has none to offer.
const REGBEE_BLUE: Color32 = rgb(0x1D4ED8);

/// Relative luminance (WCAG).
fn luminance(c: Color32) -> f32 {
    let f = |v: u8| {
        let v = v as f32 / 255.0;
        if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
}

pub fn contrast(a: Color32, b: Color32) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// White or near-black text, whichever reads better on `fill` (white wins as soon as it is good
/// enough: it is what people expect on a coloured button).
pub fn on(fill: Color32) -> Color32 {
    if contrast(fill, Color32::WHITE) >= 3.4 { Color32::WHITE } else { rgb(0x14161A) }
}

/// Moves `c` towards black or white until it can be read as text on `bg`.
fn readable(c: Color32, bg: Color32, dark: bool) -> Color32 {
    let to = if dark { Color32::WHITE } else { Color32::BLACK };
    (0..=20).map(|k| c.lerp_to_gamma(to, k as f32 * 0.04)).find(|x| contrast(*x, bg) >= 4.6).unwrap_or(to)
}

/// Palette for a system, an appearance and an accent colour.
pub fn palette(os: Os, dark: bool, accent: Option<[u8; 3]>) -> Pal {
    let raw = accent.map(|[r, g, b]| Color32::from_rgb(r, g, b)).unwrap_or(if dark { rgb(0x4C7DF0) } else { REGBEE_BLUE });
    // greys of each system: background, surface, sidebar, line
    let (bg, surface, head, line) = match (os, dark) {
        (Os::Mac, false) => (rgb(0xF5F5F7), rgb(0xFFFFFF), rgb(0xE9E9EC), rgb(0xD8D8DC)),
        (Os::Mac, true) => (rgb(0x28282A), rgb(0x1E1E20), rgb(0x323235), rgb(0x434346)),
        (Os::Windows, false) => (rgb(0xF9F9F9), rgb(0xFFFFFF), rgb(0xF0F2F5), rgb(0xE1E3E6)),
        (Os::Windows, true) => (rgb(0x272727), rgb(0x2E2E2E), rgb(0x202020), rgb(0x3D3D3D)),
        (Os::Linux, false) => (rgb(0xFAFAFB), rgb(0xFFFFFF), rgb(0xEBEBED), rgb(0xDADADE)),
        (Os::Linux, true) => (rgb(0x222226), rgb(0x1D1D20), rgb(0x2E2E32), rgb(0x3E3E44)),
    };
    let (ink, mute) = if dark { (rgb(0xECECEE), rgb(0xA6A7AD)) } else { (rgb(0x1B1C20), rgb(0x62646C)) };
    let over = |k: f32| bg.lerp_to_gamma(ink, k);
    let (btn, btn_hover, btn_border) = match (os, dark) {
        // libadwaita: filled, no border
        (Os::Linux, _) => (over(0.09), over(0.15), Color32::TRANSPARENT),
        (_, false) => (rgb(0xFFFFFF), over(0.04), over(0.18)),
        (Os::Mac, true) => (rgb(0x5A5A5E), rgb(0x68686C), rgb(0x3A3A3D)),
        (Os::Windows, true) => (rgb(0x373737), rgb(0x3F3F3F), rgb(0x4A4A4A)),
    };
    let (r, r_card, h) = match os {
        Os::Mac => (6, 10, 24.0),
        Os::Windows => (4, 8, 28.0),
        Os::Linux => (8, 12, 28.0),
    };
    let text = |light: u32, night: u32| readable(rgb(if dark { night } else { light }), surface, dark);
    Pal {
        os, dark, bg, surface, head, line, ink, mute,
        accent: readable(raw, surface, dark),
        on_accent: on(raw),
        ok: text(0x1E7F2E, 0x5BC46F),
        warn: text(0x9A5B00, 0xECA444),
        bad: text(0xC42222, 0xF58080),
        info: text(0x2464C2, 0x8FB3DE),
        sel: surface.lerp_to_gamma(raw, if dark { 0.30 } else { 0.12 }),
        window: bg,
        stripe: surface.lerp_to_gamma(ink, 0.022),
        chrome: if os == Os::Windows { head } else { bg },
        field_line: over(0.20),
        widget_bg: over(0.04),
        btn, btn_hover, btn_border,
        track: over(0.12),
        gel_accent: raw,
        gel_go: if dark { rgb(0x2F8F48) } else { rgb(0x2A8C43) },
        gel_stop: rgb(0xC93434),
        gel_wait: rgb(0xB96A0A),
        r, r_card, h,
    }
}

static PAL: RwLock<Option<Pal>> = RwLock::new(None);

pub fn pal() -> Pal {
    PAL.read().ok().and_then(|p| *p).unwrap_or_else(|| palette(Os::Linux, false, None))
}

/// Fill of the default buttons, checked boxes and progress bar.
pub fn gel_accent() -> Color32 {
    pal().gel_accent
}

/// Puts a palette in use. `follow`: the system decides between light and dark, so windows keep
/// being told when it changes.
pub fn apply(ctx: &egui::Context, p: Pal, follow: bool) {
    if let Ok(mut cur) = PAL.write() {
        *cur = Some(p);
    }
    ctx.set_style_of(Theme::Light, style(p));
    ctx.set_style_of(Theme::Dark, style(p));
    ctx.set_theme(if follow { egui::ThemePreference::System } else if p.dark { egui::ThemePreference::Dark } else { egui::ThemePreference::Light });
}

pub fn ok() -> Color32 {
    pal().ok
}
pub fn bad() -> Color32 {
    pal().bad
}
pub fn warn() -> Color32 {
    pal().warn
}
pub fn mute() -> Color32 {
    pal().mute
}

/// Semibold family (titles, values).
pub fn semibold() -> FontFamily {
    FontFamily::Name("semibold".into())
}

fn visuals(p: Pal) -> egui::Visuals {
    let mut v = if p.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    let r = CornerRadius::same(p.r);
    let (shadow_win, shadow_pop) = if p.dark { (140, 120) } else { (40, 32) };
    v.override_text_color = None;
    v.panel_fill = p.bg;
    v.window_fill = p.window;
    v.window_stroke = Stroke::new(1.0, p.line);
    v.window_corner_radius = CornerRadius::same(p.r_card);
    v.menu_corner_radius = CornerRadius::same(p.r_card);
    v.window_shadow = Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(shadow_win) };
    v.popup_shadow = Shadow { offset: [0, 4], blur: 12, spread: 0, color: Color32::from_black_alpha(shadow_pop) };
    v.faint_bg_color = p.stripe;
    v.extreme_bg_color = p.surface; // text fields, scroll bar track
    v.hyperlink_color = p.accent;
    v.warn_fg_color = p.warn;
    v.error_fg_color = p.bad;
    // text selection and the chosen entry of combo boxes
    v.selection.bg_fill = p.surface.lerp_to_gamma(p.gel_accent, if p.dark { 0.55 } else { 0.28 });
    v.selection.stroke = Stroke::new(1.0, p.ink);
    v.slider_trailing_fill = true;
    v.text_cursor.stroke = Stroke::new(1.5, p.ink);

    let w = &mut v.widgets;
    w.noninteractive.bg_fill = p.widget_bg;
    w.noninteractive.weak_bg_fill = p.widget_bg;
    w.noninteractive.bg_stroke = Stroke::new(1.0, p.line);
    // `bg_fill` is mostly used by the scroll bar handle
    w.inactive.bg_fill = p.surface.lerp_to_gamma(p.ink, 0.28);
    w.inactive.weak_bg_fill = p.surface; // combo boxes, numeric fields
    w.inactive.bg_stroke = Stroke::new(1.0, p.field_line);
    w.hovered.bg_fill = p.surface.lerp_to_gamma(p.ink, 0.42);
    w.hovered.weak_bg_fill = p.sel;
    w.hovered.bg_stroke = Stroke::new(1.0, p.accent);
    w.active.bg_fill = p.surface.lerp_to_gamma(p.ink, 0.52);
    w.active.weak_bg_fill = p.sel;
    w.active.bg_stroke = Stroke::new(1.5, p.accent);
    w.open.bg_fill = p.sel;
    w.open.weak_bg_fill = p.sel;
    w.open.bg_stroke = Stroke::new(1.0, p.accent);
    for s in [&mut w.noninteractive, &mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
        s.fg_stroke = Stroke::new(1.0, p.ink);
        s.corner_radius = r;
        s.expansion = 0.0;
    }
    v
}

/// Fields of a table or of a title: plain text until the pointer or the keyboard reaches them.
pub fn quiet_fields(ui: &mut egui::Ui) {
    let v = ui.visuals_mut();
    v.text_edit_bg_color = Some(Color32::TRANSPARENT);
    v.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    v.widgets.inactive.bg_stroke = Stroke::NONE;
}

fn style(p: Pal) -> egui::Style {
    let mut s = egui::Style { visuals: visuals(p), ..Default::default() };
    s.spacing.item_spacing = vec2(8.0, 6.0);
    s.spacing.button_padding = vec2(10.0, 4.0);
    s.spacing.interact_size = vec2(36.0, p.h);
    s.spacing.window_margin = egui::Margin::same(12);
    s.spacing.menu_margin = egui::Margin::same(5);
    s.spacing.combo_width = 90.0;
    s.spacing.scroll.bar_width = 8.0;
    // solid scroll bar handle, always visible
    s.spacing.scroll.floating = false;
    s.spacing.scroll.foreground_color = false;
    s.text_styles = BTreeMap::from([
        (TextStyle::Heading, FontId::new(18.0, semibold())),
        (TextStyle::Body, FontId::new(13.0, FontFamily::Proportional)),
        (TextStyle::Button, FontId::new(13.0, FontFamily::Proportional)),
        (TextStyle::Small, FontId::new(11.0, FontFamily::Proportional)),
        (TextStyle::Monospace, FontId::new(12.5, FontFamily::Monospace)),
    ]);
    s
}

/// Installs the fonts, once.
pub fn install(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert("inter".into(), Arc::new(FontData::from_static(include_bytes!("../../assets/fonts/Inter-Regular.ttf"))));
    fonts.font_data.insert("inter-semibold".into(), Arc::new(FontData::from_static(include_bytes!("../../assets/fonts/Inter-SemiBold.ttf"))));
    // Inter first; egui's fonts stay as fallback (symbols, emoji).
    fonts.families.entry(FontFamily::Proportional).or_default().insert(0, "inter".into());
    let mut semi = vec!["inter-semibold".to_owned()];
    semi.extend(fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default());
    fonts.families.insert(semibold(), semi);
    ctx.set_fonts(fonts);
}

/// Status icon: "✔" check, "✘" cross, "i" information, "!" warning, drawn in a honeycomb cell of
/// the status colour. Drawn rather than typed: some system (emoji) fonts
/// ignore the text colour.
pub fn status_icon(ui: &mut egui::Ui, kind: &str, col: Color32) -> egui::Response {
    let size = 15.0;
    let (r, resp) = ui.allocate_exact_size(vec2(size + 1.0, size + 1.0), egui::Sense::hover());
    if kind.is_empty() || !ui.is_rect_visible(r) {
        return resp;
    }
    let p = ui.painter();
    p.add(super::aqua::cell_shape(r.center(), size, col));
    let glyph = on(col);
    let st = Stroke::new(1.6, glyph);
    let o = r.center() - vec2(size, size) / 2.0;
    let at = |x: f32, y: f32| pos2(o.x + x * size, o.y + y * size);
    match kind {
        "✔" | "✓" => {
            p.add(egui::Shape::line(vec![at(0.27, 0.53), at(0.44, 0.70), at(0.74, 0.32)], st));
        }
        "✘" | "✗" => {
            p.line_segment([at(0.32, 0.32), at(0.68, 0.68)], st);
            p.line_segment([at(0.68, 0.32), at(0.32, 0.68)], st);
        }
        "!" => {
            p.line_segment([at(0.5, 0.24), at(0.5, 0.58)], st);
            p.circle_filled(at(0.5, 0.75), 1.2, glyph);
        }
        _ => {
            p.circle_filled(at(0.5, 0.27), 1.2, glyph);
            p.line_segment([at(0.5, 0.43), at(0.5, 0.77)], st);
        }
    }
    resp
}

/// Status icon followed by its text in the same colour ("✔ consistent", "✘ 2 to fix"…).
pub fn status_text(ui: &mut egui::Ui, kind: &str, col: Color32, text: impl Into<String>, strong: bool) -> egui::Response {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        status_icon(ui, kind, col);
        let t = RichText::new(text.into()).color(col);
        ui.label(if strong { t.strong() } else { t });
    })
    .response
}

/// Like [`status_text`], for a long message: it goes on to the next line instead of being cut off.
pub fn status_wrapped(ui: &mut egui::Ui, kind: &str, col: Color32, text: impl Into<String>) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        status_icon(ui, kind, col);
        ui.add(egui::Label::new(RichText::new(text.into()).color(col)).wrap());
    });
}

/// Logo (magnifying glass + honeycomb) drawn as vectors, `size` in points.
pub fn logo(ui: &mut egui::Ui, size: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(size, size), egui::Sense::hover());
    paint_logo(ui.painter(), rect);
}

pub fn paint_logo(painter: &egui::Painter, rect: Rect) {
    // Coordinates in a 100 × 100 box. Magnifying glass + honeycomb with gel relief: blue gel handle
    // and ring, domed cells, glossy lens.
    use super::aqua::gloss;
    let k = rect.width() / 100.0;
    let at = |x: f32, y: f32| pos2(rect.min.x + x * k, rect.min.y + y * k);
    let blue = Color32::from_rgb(0x1D, 0x4E, 0xD8);
    let (blue_hi, blue_lo) = (blue.lerp_to_gamma(Color32::WHITE, 0.55), blue.lerp_to_gamma(Color32::BLACK, 0.40));
    let amber = Color32::from_rgb(0xF5, 0x9E, 0x0B);
    let honey = Color32::from_rgb(0xFD, 0xE6, 0x8A);
    let brown = Color32::from_rgb(0xB4, 0x53, 0x09);
    let dark = Color32::from_rgb(0x45, 0x1A, 0x03);
    // circular arc (angles in degrees, 0 = right, clockwise on screen)
    let arc = |cx: f32, cy: f32, r: f32, a0: f32, a1: f32| -> Vec<egui::Pos2> {
        (0..=24).map(|i| (a0 + (a1 - a0) * i as f32 / 24.0).to_radians()).map(|a| at(cx + r * a.cos(), cy + r * a.sin())).collect()
    };

    // drop shadow of the whole magnifying glass
    let shadow = Color32::from_black_alpha(45);
    painter.line_segment([at(68.0, 69.5), at(93.0, 94.5)], Stroke::new(10.0 * k, shadow));
    painter.circle_stroke(at(40.0, 41.8), 36.0 * k, Stroke::new(7.0 * k, shadow));

    // handle: gel cylinder (dark edge, blue core, highlight on top)
    painter.line_segment([at(67.0, 67.0), at(92.0, 92.0)], Stroke::new(10.0 * k, blue_lo));
    painter.circle_filled(at(92.0, 92.0), 5.0 * k, blue_lo);
    painter.line_segment([at(67.0, 67.0), at(91.0, 91.0)], Stroke::new(6.5 * k, blue));
    painter.line_segment([at(69.5, 67.5), at(91.5, 89.5)], Stroke::new(2.2 * k, blue_hi));

    // lens: very light blue disc behind the cells
    painter.circle_filled(at(40.0, 40.0), 33.0 * k, Color32::from_rgba_unmultiplied(205, 225, 255, 110));

    // ring: dark edge, blue body, highlight at the top left
    painter.circle_stroke(at(40.0, 40.0), 36.0 * k, Stroke::new(7.0 * k, blue_lo));
    painter.circle_stroke(at(40.0, 40.0), 36.0 * k, Stroke::new(4.6 * k, blue));
    painter.add(egui::Shape::line(arc(40.0, 40.0, 37.0, 190.0, 285.0), Stroke::new(1.8 * k, blue_hi)));

    // Seven cells: centre, then the ring around it (centre, bit shown, colour), each one domed:
    // light at the top, deeper at the bottom.
    let cells: [(f32, f32, &str, Color32); 7] = [
        (40.0, 40.0, "1", amber),
        (61.65, 40.0, "0", honey),
        (18.35, 40.0, "0", honey),
        (50.83, 58.75, "1", honey),
        (29.17, 58.75, "0", honey),
        (50.83, 21.25, "0", honey),
        (29.17, 21.25, "1", honey),
    ];
    for (cx, cy, bit, fill) in cells {
        let r = 11.6;
        let pts: Vec<_> = (0..6)
            .map(|i| {
                let a = (60.0 * i as f32 + 30.0).to_radians();
                at(cx + r * a.cos(), cy + r * a.sin())
            })
            .collect();
        let shade = |p: egui::Pos2| {
            let t = ((p.y - at(cx, cy - r).y) / (2.0 * r * k)).clamp(0.0, 1.0);
            if t < 0.5 {
                fill.lerp_to_gamma(Color32::WHITE, 0.55 * (1.0 - t * 2.0))
            } else {
                fill.lerp_to_gamma(brown, 0.28 * (t - 0.5) * 2.0)
            }
        };
        let mut m = egui::Mesh::default();
        let c = at(cx, cy);
        m.colored_vertex(c, shade(c));
        for (i, p) in pts.iter().enumerate() {
            m.colored_vertex(*p, shade(*p));
            m.add_triangle(0, i as u32 + 1, (i as u32 + 1) % 6 + 1);
        }
        painter.add(egui::Shape::mesh(m));
        painter.add(egui::Shape::closed_line(pts, Stroke::new((1.5 * k).max(0.6), brown)));
        if k > 0.35 {
            painter.text(at(cx, cy), Align2::CENTER_CENTER, bit, FontId::monospace((13.0 * k).max(7.0)), dark);
        }
    }

    // lens highlight, over the cells
    let g = Rect::from_min_max(at(14.0, 9.0), at(58.0, 34.0));
    painter.add(gloss(g, 190));
}
