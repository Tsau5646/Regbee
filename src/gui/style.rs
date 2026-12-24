//! Window look: Aqua (light) and Graphite (dark) palettes, Inter font, corner radii and spacing,
//! vector logo. The gel effects are in `aqua.rs`.

use eframe::egui::{self, epaint::Shadow, pos2, vec2, Align2, Color32, CornerRadius, FontData, FontFamily, FontId, Rect, RichText, Stroke, TextStyle, Theme};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Colours of one appearance: base colours (`bg`, `surface`, …) plus the Aqua-specific ones
/// (toolbars, list headers, neutral gels).
#[derive(Clone, Copy)]
pub struct Pal {
    /// Dark appearance (Graphite).
    pub dark: bool,
    pub bg: Color32,
    pub surface: Color32,
    /// Sidebar background (device list).
    pub head: Color32,
    pub line: Color32,
    pub ink: Color32,
    pub mute: Color32,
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
    /// Toolbars (menus, status): top, bottom, separator line.
    pub chrome: (Color32, Color32, Color32),
    /// List header: top, bottom, line under the header.
    pub list_head: (Color32, Color32, Color32),
    /// List frame.
    pub frame: Color32,
    /// Line between the sidebar and the content.
    pub side_line: Color32,
    /// Text field border.
    pub field_line: Color32,
    /// Background of non-interactive elements (separators, frames).
    pub widget_bg: Color32,
    /// Neutral gel of ordinary buttons: (top, below the top), (below the edge, bottom), border.
    pub gel_top: (Color32, Color32),
    pub gel_bottom: (Color32, Color32),
    pub gel_border: Color32,
    /// Recessed track (progress bar).
    pub track: (Color32, Color32, Color32),
    /// Check mark and dot of checked boxes and radio buttons.
    pub mark: Color32,
    /// Coloured gels: accent (default button), green (start), red (stop, danger), orange (pause,
    /// compare).
    pub gel_accent: Color32,
    pub gel_go: Color32,
    pub gel_stop: Color32,
    pub gel_wait: Color32,
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

/// Aqua (light): glossy controls on neutral, light backgrounds; blue only for the accent.
pub const AQUA: Pal = Pal {
    dark: false,
    bg: rgb(0xF6F6F7), surface: rgb(0xFFFFFF), head: rgb(0xEEEEF0), line: rgb(0xD9D9DD), ink: rgb(0x16161A), mute: rgb(0x6A6A72),
    accent: rgb(0x2B6CD0), on_accent: rgb(0xFFFFFF), ok: rgb(0x1E7F2E), warn: rgb(0xB26200), bad: rgb(0xC42222), info: rgb(0x2464C2), sel: rgb(0xE3ECFA),
    window: rgb(0xF6F6F7), stripe: rgb(0xF7F7F9),
    chrome: (rgb(0xFAFAFB), rgb(0xF0F0F2), rgb(0xD6D6DA)),
    list_head: (rgb(0xFFFFFF), rgb(0xF5F5F7), rgb(0xDDDDE1)),
    frame: rgb(0xD6D6DA), side_line: rgb(0xDCDCE0), field_line: rgb(0xC6C6CC), widget_bg: rgb(0xF1F1F3),
    gel_top: (rgb(0xFFFFFF), rgb(0xF8F8F9)), gel_bottom: (rgb(0xEEEEF0), rgb(0xFBFBFC)), gel_border: rgb(0xB4B4BA),
    track: (rgb(0xE4E4E8), rgb(0xFBFBFC), rgb(0xC4C4CA)),
    mark: rgb(0x10243F),
    gel_accent: rgb(0x3A8AE6), gel_go: rgb(0x34A853), gel_stop: rgb(0xD83B3B), gel_wait: rgb(0xEE8A1C),
};

/// Graphite: dark appearance, charcoal grey, steel-grey gels.
pub const GRAPHITE: Pal = Pal {
    dark: true,
    bg: rgb(0x2A2B2E), surface: rgb(0x1E1F22), head: rgb(0x303236), line: rgb(0x45474C), ink: rgb(0xE6E7EA), mute: rgb(0x9CA1A9),
    accent: rgb(0x9DB6D6), on_accent: rgb(0xFFFFFF), ok: rgb(0x5BC46F), warn: rgb(0xECA444), bad: rgb(0xF07070), info: rgb(0x8FB3DE), sel: rgb(0x3A4250),
    window: rgb(0x2F3033), stripe: rgb(0x26272A),
    chrome: (rgb(0x4A4C51), rgb(0x35373B), rgb(0x141517)),
    list_head: (rgb(0x3C3E43), rgb(0x2F3135), rgb(0x141517)),
    frame: rgb(0x141517), side_line: rgb(0x141517), field_line: rgb(0x5A5D63), widget_bg: rgb(0x333539),
    gel_top: (rgb(0x6C6F75), rgb(0x56595F)), gel_bottom: (rgb(0x46494E), rgb(0x5A5D63)), gel_border: rgb(0x16171A),
    track: (rgb(0x16171A), rgb(0x34363A), rgb(0x101113)),
    mark: rgb(0xFFFFFF),
    gel_accent: rgb(0x6E8299), gel_go: rgb(0x2F8F48), gel_stop: rgb(0xB83838), gel_wait: rgb(0xC77A1E),
};

static GRAPHITE_ON: AtomicBool = AtomicBool::new(false);

pub fn pal() -> Pal {
    if GRAPHITE_ON.load(Ordering::Relaxed) {
        GRAPHITE
    } else {
        AQUA
    }
}

/// Base colour of the accent gels (default buttons, checked boxes, progress bar): lighter than
/// the text accent so the highlight has depth.
pub fn gel_accent() -> Color32 {
    pal().gel_accent
}

/// Applies Aqua (light) or Graphite (dark).
pub fn apply(ctx: &egui::Context, graphite: bool) {
    GRAPHITE_ON.store(graphite, Ordering::Relaxed);
    let p = pal();
    ctx.set_style_of(Theme::Light, style(p));
    ctx.set_style_of(Theme::Dark, style(p));
    ctx.set_theme(if p.dark { egui::ThemePreference::Dark } else { egui::ThemePreference::Light });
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
    let r4 = CornerRadius::same(4);
    let gel = p.gel_accent;
    let (shadow_win, shadow_pop) = if p.dark { (140, 120) } else { (40, 32) };
    v.override_text_color = None;
    v.panel_fill = p.bg;
    v.window_fill = p.window;
    v.window_stroke = Stroke::new(1.0, if p.dark { rgb(0x101113) } else { rgb(0xC8C8CE) });
    v.window_corner_radius = CornerRadius::same(10);
    v.menu_corner_radius = CornerRadius::same(8);
    v.window_shadow = Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(shadow_win) };
    v.popup_shadow = Shadow { offset: [0, 4], blur: 12, spread: 0, color: Color32::from_black_alpha(shadow_pop) };
    v.faint_bg_color = p.stripe;
    v.extreme_bg_color = p.surface; // text fields, scroll bar track
    v.hyperlink_color = p.accent;
    v.warn_fg_color = p.warn;
    v.error_fg_color = p.bad;
    // text selection and the chosen entry of combo boxes
    v.selection.bg_fill = if p.dark { gel.lerp_to_gamma(Color32::BLACK, 0.35) } else { p.accent.lerp_to_gamma(Color32::WHITE, 0.62) };
    v.selection.stroke = Stroke::new(1.0, p.ink);
    v.slider_trailing_fill = true;
    v.text_cursor.stroke = Stroke::new(1.5, p.ink);

    let field = Stroke::new(1.0, p.field_line);
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = p.widget_bg;
    w.noninteractive.weak_bg_fill = p.widget_bg;
    w.noninteractive.bg_stroke = Stroke::new(1.0, p.line);
    w.noninteractive.fg_stroke = Stroke::new(1.0, p.ink);
    w.noninteractive.corner_radius = r4;

    // `bg_fill` is mostly used by the scroll bar handle: accent gel
    w.inactive.bg_fill = gel.lerp_to_gamma(Color32::WHITE, 0.15);
    w.inactive.weak_bg_fill = p.surface; // combo boxes, numeric fields
    w.inactive.bg_stroke = field;
    w.inactive.fg_stroke = Stroke::new(1.0, p.ink);
    w.inactive.corner_radius = r4;

    w.hovered.bg_fill = gel;
    w.hovered.weak_bg_fill = p.sel;
    w.hovered.bg_stroke = Stroke::new(1.0, gel.lerp_to_gamma(Color32::BLACK, 0.2));
    w.hovered.fg_stroke = Stroke::new(1.0, p.ink);
    w.hovered.corner_radius = r4;
    w.hovered.expansion = 0.0;

    w.active.bg_fill = gel.lerp_to_gamma(Color32::BLACK, 0.15);
    w.active.weak_bg_fill = p.sel;
    w.active.bg_stroke = Stroke::new(1.5, gel.lerp_to_gamma(Color32::BLACK, 0.25));
    w.active.fg_stroke = Stroke::new(1.0, p.ink);
    w.active.corner_radius = r4;
    w.active.expansion = 0.0;

    w.open.bg_fill = p.sel;
    w.open.weak_bg_fill = p.sel;
    w.open.bg_stroke = Stroke::new(1.0, gel.lerp_to_gamma(Color32::BLACK, 0.2));
    w.open.fg_stroke = Stroke::new(1.0, p.ink);
    w.open.corner_radius = r4;
    v
}

fn style(p: Pal) -> egui::Style {
    let mut s = egui::Style { visuals: visuals(p), ..Default::default() };
    s.spacing.item_spacing = vec2(8.0, 6.0);
    s.spacing.button_padding = vec2(10.0, 4.0);
    s.spacing.interact_size = vec2(36.0, 24.0);
    s.spacing.window_margin = egui::Margin::same(12);
    s.spacing.menu_margin = egui::Margin::same(5);
    s.spacing.combo_width = 90.0;
    s.spacing.scroll.bar_width = 10.0;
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

/// Installs fonts and styles (light and dark) once.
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
    apply(ctx, false);
}

/// Status icon as a gel bead: "✔" check, "✘" cross, "i" information, "!" warning, drawn in
/// white on a bead of the status colour. Drawn rather than typed: some system (emoji) fonts
/// ignore the text colour.
pub fn status_icon(ui: &mut egui::Ui, kind: &str, col: Color32) -> egui::Response {
    let size = 15.0;
    let (r, resp) = ui.allocate_exact_size(vec2(size + 1.0, size + 1.0), egui::Sense::hover());
    if kind.is_empty() || !ui.is_rect_visible(r) {
        return resp;
    }
    let p = ui.painter();
    // in dark mode the status colours are light: darken the bead so the white stays readable
    let base = if pal().dark { col.lerp_to_gamma(Color32::BLACK, 0.30) } else { col };
    p.extend(super::aqua::bead_shapes(r.center(), size, base));
    let glyph = Color32::WHITE;
    let st = Stroke::new(1.8, glyph);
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
