//! Habillage de la fenêtre, repris de la maquette : palette claire/sombre, police Inter,
//! arrondis et espacements, logo dessiné en vectoriel.

use eframe::egui::{self, epaint::Shadow, pos2, vec2, Align2, Color32, CornerRadius, FontData, FontFamily, FontId, Rect, Stroke, TextStyle, Theme};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Palette de la maquette (variables CSS `--bg`, `--surface`, …).
#[derive(Clone, Copy)]
pub struct Pal {
    pub bg: Color32,
    pub surface: Color32,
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
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

pub const LIGHT: Pal = Pal {
    bg: rgb(0xF3F4F6), surface: rgb(0xFFFFFF), head: rgb(0xF3F4F6), line: rgb(0xD9DDE3), ink: rgb(0x1A202C), mute: rgb(0x5B6472),
    accent: rgb(0x1D4ED8), on_accent: rgb(0xFFFFFF), ok: rgb(0x15803D), warn: rgb(0xB45309), bad: rgb(0xB91C1C), info: rgb(0x1D63B8), sel: rgb(0xE8EEFC),
};

pub const DARK: Pal = Pal {
    bg: rgb(0x111418), surface: rgb(0x1A1F26), head: rgb(0x212832), line: rgb(0x2F3742), ink: rgb(0xE8ECF1), mute: rgb(0x9AA4B2),
    accent: rgb(0x7AA2FF), on_accent: rgb(0x0B1220), ok: rgb(0x4ADE80), warn: rgb(0xF5A524), bad: rgb(0xF87171), info: rgb(0x7DB4F0), sel: rgb(0x1F2B44),
};

static IS_DARK: AtomicBool = AtomicBool::new(false);

/// À appeler à chaque image : mémorise le thème effectivement affiché.
pub fn sync(ctx: &egui::Context) {
    IS_DARK.store(ctx.global_style().visuals.dark_mode, Ordering::Relaxed);
}

pub fn pal() -> Pal {
    if IS_DARK.load(Ordering::Relaxed) {
        DARK
    } else {
        LIGHT
    }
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

/// Famille « semi-gras » (titres, valeurs).
pub fn semibold() -> FontFamily {
    FontFamily::Name("semibold".into())
}

fn visuals(p: Pal, dark: bool) -> egui::Visuals {
    let mut v = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    let r8 = CornerRadius::same(8);
    let r6 = CornerRadius::same(6);
    v.override_text_color = None;
    v.panel_fill = p.bg;
    v.window_fill = p.surface;
    v.window_stroke = Stroke::new(1.0, p.line);
    v.window_corner_radius = CornerRadius::same(10);
    v.menu_corner_radius = CornerRadius::same(10);
    v.window_shadow = Shadow { offset: [0, 10], blur: 28, spread: 0, color: Color32::from_black_alpha(if dark { 130 } else { 60 }) };
    v.popup_shadow = v.window_shadow;
    v.faint_bg_color = p.head;
    v.extreme_bg_color = p.surface; // fond des champs de saisie
    v.hyperlink_color = p.accent;
    v.warn_fg_color = p.warn;
    v.error_fg_color = p.bad;
    v.selection.bg_fill = p.accent;
    v.selection.stroke = Stroke::new(1.0, p.on_accent);
    v.slider_trailing_fill = true;

    let w = &mut v.widgets;
    w.noninteractive.bg_fill = p.surface;
    w.noninteractive.weak_bg_fill = p.surface;
    w.noninteractive.bg_stroke = Stroke::new(1.0, p.line);
    w.noninteractive.fg_stroke = Stroke::new(1.0, p.ink);
    w.noninteractive.corner_radius = r8;

    w.inactive.bg_fill = p.surface;
    w.inactive.weak_bg_fill = p.surface;
    w.inactive.bg_stroke = Stroke::new(1.0, p.line);
    w.inactive.fg_stroke = Stroke::new(1.0, p.ink);
    w.inactive.corner_radius = r8;

    w.hovered.bg_fill = p.sel;
    w.hovered.weak_bg_fill = p.sel;
    w.hovered.bg_stroke = Stroke::new(1.0, p.accent);
    w.hovered.fg_stroke = Stroke::new(1.0, p.ink);
    w.hovered.corner_radius = r8;
    w.hovered.expansion = 0.0;

    w.active.bg_fill = p.sel;
    w.active.weak_bg_fill = p.sel;
    w.active.bg_stroke = Stroke::new(1.5, p.accent);
    w.active.fg_stroke = Stroke::new(1.0, p.ink);
    w.active.corner_radius = r8;
    w.active.expansion = 0.0;

    w.open.bg_fill = p.sel;
    w.open.weak_bg_fill = p.sel;
    w.open.bg_stroke = Stroke::new(1.0, p.accent);
    w.open.fg_stroke = Stroke::new(1.0, p.ink);
    w.open.corner_radius = r6;
    v
}

fn style(p: Pal, dark: bool) -> egui::Style {
    let mut s = egui::Style { visuals: visuals(p, dark), ..Default::default() };
    s.spacing.item_spacing = vec2(8.0, 6.0);
    s.spacing.button_padding = vec2(10.0, 4.0);
    s.spacing.interact_size = vec2(36.0, 26.0);
    s.spacing.window_margin = egui::Margin::same(12);
    s.spacing.menu_margin = egui::Margin::same(5);
    s.spacing.combo_width = 90.0;
    s.spacing.scroll.bar_width = 8.0;
    s.text_styles = BTreeMap::from([
        (TextStyle::Heading, FontId::new(18.0, semibold())),
        (TextStyle::Body, FontId::new(13.0, FontFamily::Proportional)),
        (TextStyle::Button, FontId::new(13.0, FontFamily::Proportional)),
        (TextStyle::Small, FontId::new(11.0, FontFamily::Proportional)),
        (TextStyle::Monospace, FontId::new(12.5, FontFamily::Monospace)),
    ]);
    s
}

/// Installe polices et styles (clair et sombre) une fois pour toutes.
pub fn install(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert("inter".into(), Arc::new(FontData::from_static(include_bytes!("../../assets/fonts/Inter-Regular.ttf"))));
    fonts.font_data.insert("inter-semibold".into(), Arc::new(FontData::from_static(include_bytes!("../../assets/fonts/Inter-SemiBold.ttf"))));
    // Inter en premier ; les polices d'egui restent en secours (symboles, émojis).
    fonts.families.entry(FontFamily::Proportional).or_default().insert(0, "inter".into());
    let mut semi = vec!["inter-semibold".to_owned()];
    semi.extend(fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default());
    fonts.families.insert(semibold(), semi);
    ctx.set_fonts(fonts);
    ctx.set_style_of(Theme::Light, style(LIGHT, false));
    ctx.set_style_of(Theme::Dark, style(DARK, true));
}

/// Icône d'état dessinée : « ✔ » coche, « ✘ » croix, « i » information, « ! » avertissement.
/// Dessinée au lieu d'un caractère : certaines polices système (emojis) ignorent la couleur du texte.
pub fn status_icon(ui: &mut egui::Ui, kind: &str, col: Color32) -> egui::Response {
    let size = 14.0;
    let (r, resp) = ui.allocate_exact_size(vec2(size, size), egui::Sense::hover());
    if kind.is_empty() {
        return resp;
    }
    let p = ui.painter();
    let st = Stroke::new(2.0, col);
    let at = |x: f32, y: f32| pos2(r.min.x + x * size, r.min.y + y * size);
    match kind {
        "✔" | "✓" => {
            p.line_segment([at(0.12, 0.55), at(0.40, 0.82)], st);
            p.line_segment([at(0.40, 0.82), at(0.90, 0.20)], st);
        }
        "✘" | "✗" => {
            p.line_segment([at(0.20, 0.20), at(0.80, 0.80)], st);
            p.line_segment([at(0.80, 0.20), at(0.20, 0.80)], st);
        }
        "!" => {
            p.line_segment([at(0.5, 0.10), at(0.5, 0.60)], st);
            p.circle_filled(at(0.5, 0.86), 1.5, col);
        }
        _ => {
            p.circle_filled(at(0.5, 0.16), 1.5, col);
            p.line_segment([at(0.5, 0.40), at(0.5, 0.90)], st);
        }
    }
    resp
}

/// Logo (loupe + alvéoles) tracé en vectoriel, `size` en points.
pub fn logo(ui: &mut egui::Ui, size: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(size, size), egui::Sense::hover());
    paint_logo(ui.painter(), rect);
}

pub fn paint_logo(painter: &egui::Painter, rect: Rect) {
    // Coordonnées de la maquette : viewBox 0 0 100 100.
    let k = rect.width() / 100.0;
    let at = |x: f32, y: f32| pos2(rect.min.x + x * k, rect.min.y + y * k);
    let blue = Color32::from_rgb(0x1D, 0x4E, 0xD8);
    let amber = Color32::from_rgb(0xF5, 0x9E, 0x0B);
    let honey = Color32::from_rgb(0xFD, 0xE6, 0x8A);
    let brown = Color32::from_rgb(0xB4, 0x53, 0x09);
    let dark = Color32::from_rgb(0x45, 0x1A, 0x03);
    // Manche puis cercle.
    painter.line_segment([at(67.0, 67.0), at(92.0, 92.0)], Stroke::new(10.0 * k, blue));
    painter.circle_filled(at(92.0, 92.0), 5.0 * k, blue);
    painter.circle_stroke(at(40.0, 40.0), 36.0 * k, Stroke::new(7.0 * k, blue));
    // Sept alvéoles : centre puis couronne (centres, bit affiché, couleur).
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
        let pts: Vec<_> = (0..6)
            .map(|i| {
                let a = (60.0 * i as f32 + 30.0).to_radians();
                at(cx + 11.6 * a.cos(), cy + 11.6 * a.sin())
            })
            .collect();
        painter.add(egui::Shape::convex_polygon(pts, fill, Stroke::new((1.5 * k).max(0.6), brown)));
        if k > 0.35 {
            painter.text(at(cx, cy), Align2::CENTER_CENTER, bit, FontId::monospace((13.0 * k).max(7.0)), dark);
        }
    }
}
