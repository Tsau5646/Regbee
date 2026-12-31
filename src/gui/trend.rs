//! Curves of the live view: the small one in a table row, and its enlarged window.

use crate::aqua::AquaUi;
use crate::oswin::OsWindow;
use eframe::egui::{self, pos2, Color32, RichText};
use egui_plot::{HoverPosition, Line, Plot, Points};
use regbee::conv::fmt_num;
use regbee::history::{segments, History, Key, Point};
use regbee::prefs::Lang;
use std::collections::VecDeque;

fn range(q: &VecDeque<Point>) -> Option<(f64, f64)> {
    q.iter().filter_map(|p| p.v).fold(None, |r, v| Some(r.map_or((v, v), |(lo, hi): (f64, f64)| (lo.min(v), hi.max(v)))))
}

/// Curve filling the cell width, scaled between its own minimum and maximum. Click to enlarge.
pub fn sparkline(ui: &mut egui::Ui, q: &VecDeque<Point>, lang: Lang, height: f32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2((ui.available_width() - 6.0).max(20.0), height), egui::Sense::click());
    let Some((lo, hi)) = range(q) else { return resp };
    if ui.is_rect_visible(rect) {
        let inner = rect.shrink(2.0);
        let (t0, t1) = (q.front().map_or(0.0, |p| p.t), q.back().map_or(0.0, |p| p.t));
        let x = |t: f64| if t1 > t0 { inner.left() + ((t - t0) / (t1 - t0)) as f32 * inner.width() } else { inner.center().x };
        // constant value: a line in the middle
        let y = |v: f64| if hi > lo { inner.bottom() - ((v - lo) / (hi - lo)) as f32 * inner.height() } else { inner.center().y };
        let color = crate::style::pal().accent;
        for s in segments(q) {
            let pts: Vec<_> = s.iter().map(|&(t, v)| pos2(x(t), y(v))).collect();
            if pts.len() == 1 {
                ui.painter().circle_filled(pts[0], 1.5, color);
            } else {
                ui.painter().add(egui::Shape::line(pts, egui::Stroke::new(1.3, color)));
            }
        }
    }
    let tip = format!("min {} · max {}\n{}", fmt_num(lo), fmt_num(hi), lang.pick("Cliquer pour agrandir", "Click to enlarge"));
    resp.on_hover_text(tip).on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// UTC time of day of a Unix time.
fn clock(t: f64) -> String {
    let s = t.max(0.0) as u64 % 86_400;
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

/// Enlarged curve. Returns the CSV to save when the export button is clicked.
pub fn window(ctx: &egui::Context, open: &mut bool, name: &str, unit: &str, history: Option<&History>, key: &Key, lang: Lang) -> Option<String> {
    let mut export = None;
    let title = format!("{} · {name}", lang.pick("Courbe", "Trend"));
    OsWindow::new(title).id_salt("trend").open(open).default_size([720.0, 420.0]).scroll(false).show(ctx, |ui| {
        let Some(q) = history.and_then(|h| h.get(key)) else {
            ui.label(RichText::new(lang.pick("Pas de valeurs : lance la vue en direct. La courbe repart de zéro si la ligne est modifiée.", "No values: start the live view. The curve starts again if the row is changed.")).color(crate::style::mute()));
            return;
        };
        let end = q.back().map_or(0.0, |p| p.t);
        ui.horizontal(|ui| {
            if let Some((lo, hi)) = range(q) {
                let last = q.iter().rev().find_map(|p| p.v).map(fmt_num).unwrap_or_default();
                ui.label(format!("{} {last} {unit}   min {}   max {}", lang.pick("dernière", "last"), fmt_num(lo), fmt_num(hi)));
            }
            if ui.gel(lang.pick("Exporter en CSV…", "Export to CSV…")).clicked() {
                export = Some(regbee::history::to_csv(q));
            }
        });
        let color: Color32 = crate::style::pal().accent;
        let unit = unit.to_string();
        Plot::new("trend_plot")
            .x_axis_formatter(|m, _| format!("{} s", fmt_num((m.value * 10.0).round() / 10.0)))
            .label_formatter(move |p| match p {
                HoverPosition::NearDataPoint { position, .. } => Some(format!("{} {unit}\n{} UTC", fmt_num(position.y), clock(end + position.x))),
                HoverPosition::Elsewhere { .. } => None,
            })
            .show(ui, |plot| {
                // one name for every piece: they are the same curve
                for s in segments(q) {
                    let pts: Vec<[f64; 2]> = s.iter().map(|&(t, v)| [t - end, v]).collect();
                    if pts.len() == 1 {
                        plot.points(Points::new("v", pts).color(color).radius(2.5));
                    } else {
                        plot.line(Line::new("v", pts).color(color));
                    }
                }
            });
    });
    export
}
