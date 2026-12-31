//! Bit view: clickable grid (decoder, "Readings of row" window) and compact strip for the exchange
//! table. Handy for digital inputs / outputs packed into a register.

use super::aqua::{gel_shapes, Look};
use super::style;
use regbee::prefs::tr;
use eframe::egui::{self, pos2, vec2, Align2, Color32, CornerRadius, FontId, Rect, RichText, Sense, Stroke, StrokeKind, Ui};

const CELL: f32 = 22.0;
const GAP: f32 = 3.0;
/// Extra space between two bytes.
const BYTE_GAP: f32 = 7.0;

fn on_color() -> Color32 {
    style::pal().gel_go
}

/// One cell: green gel "1" or empty box "0".
fn cell(ui: &mut Ui, on: bool, editable: bool, tip: &str) -> egui::Response {
    let sense = if editable { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(vec2(CELL, CELL), sense);
    if ui.is_rect_visible(rect) {
        let p = style::pal();
        let font = FontId::monospace(12.0);
        if on {
            let mut look = Look::vivid(on_color());
            if resp.is_pointer_button_down_on() {
                look = look.pressed();
            }
            ui.painter().extend(gel_shapes(rect, 5.0, look));
            ui.painter().text(rect.center(), Align2::CENTER_CENTER, "1", font, Color32::WHITE);
        } else {
            let fill = if resp.hovered() && editable { p.sel } else { p.surface };
            ui.painter().rect(rect, CornerRadius::same(5), fill, Stroke::new(1.0, p.field_line), StrokeKind::Inside);
            ui.painter().text(rect.center(), Align2::CENTER_CENTER, "0", font, p.mute);
        }
    }
    let resp = if editable { resp.on_hover_cursor(egui::CursorIcon::PointingHand) } else { resp };
    resp.on_hover_text(tip)
}

fn index_label(ui: &mut Ui, text: String) {
    let (rect, _) = ui.allocate_exact_size(vec2(CELL, 12.0), Sense::hover());
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, FontId::monospace(9.5), style::pal().mute);
}

fn gap_after(col: usize, per_row: usize) -> f32 {
    if col + 1 == per_row { 0.0 } else if (col + 1) % 8 == 0 { BYTE_GAP } else { GAP }
}

/// Bit grid of a `bits`-bit value (16 per row, most significant bit on the left, as a binary
/// number is read). `row_label(r)` names row r (e.g. "Reg. 40001"). Returns the clicked bit
/// (bit 0 = least significant) when the grid is editable.
pub fn number_grid(ui: &mut Ui, id: impl std::hash::Hash + std::fmt::Debug, logical: u64, bits: u32, editable: bool, row_label: &dyn Fn(u32) -> Option<String>) -> Option<u32> {
    let per_row = bits.min(16) as usize;
    let rows = bits / per_row as u32;
    let mut clicked = None;
    let tip_edit = tr("Cliquer pour basculer ce bit", "Click to toggle this bit");
    ui.push_id(id, |ui| {
        let label_w = if (0..rows).any(|r| row_label(r).is_some()) { 70.0 } else { 0.0 };
        for r in 0..rows {
            let hi = bits - 1 - r * per_row as u32;
            // bit numbers
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                ui.add_space(label_w);
                for c in 0..per_row {
                    index_label(ui, (hi - c as u32).to_string());
                    ui.add_space(gap_after(c, per_row));
                }
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                if label_w > 0.0 {
                    let (rect, _) = ui.allocate_exact_size(vec2(label_w, CELL), Sense::hover());
                    if let Some(l) = row_label(r) {
                        ui.painter().text(pos2(rect.left(), rect.center().y), Align2::LEFT_CENTER, l, FontId::proportional(11.5), style::pal().mute);
                    }
                }
                for c in 0..per_row {
                    let i = hi - c as u32;
                    let on = logical >> i & 1 == 1;
                    let tip = format!("{} {i}{}", tr("Bit", "Bit"), if editable { format!(" · {tip_edit}") } else { String::new() });
                    if cell(ui, on, editable, &tip).clicked() {
                        clicked = Some(i);
                    }
                    ui.add_space(gap_after(c, per_row));
                }
            });
            ui.add_space(4.0);
        }
        let act = regbee::conv::active_bits(logical, bits);
        let list = if act.is_empty() { tr("aucun", "none").to_string() } else { act.iter().map(|b| b.to_string()).collect::<Vec<_>>().join(", ") };
        ui.label(RichText::new(format!("{} {list}", tr("Bits à 1 :", "Bits set:"))).small().color(style::pal().mute));
    });
    clicked
}

/// Bit list (FC01 / FC02 answer: coils or discrete inputs) in address order, 16 per row.
/// Read-only.
pub fn list_grid(ui: &mut Ui, id: impl std::hash::Hash + std::fmt::Debug, vals: &[bool]) {
    ui.push_id(id, |ui| {
        for (r, chunk) in vals.chunks(16).enumerate() {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                for c in 0..chunk.len() {
                    index_label(ui, (r * 16 + c).to_string());
                    ui.add_space(gap_after(c, 16));
                }
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                for (c, &on) in chunk.iter().enumerate() {
                    cell(ui, on, false, &format!("{} {}", tr("Bit n°", "Bit no."), r * 16 + c));
                    ui.add_space(gap_after(c, 16));
                }
            });
            ui.add_space(4.0);
        }
        let on: Vec<String> = vals.iter().enumerate().filter(|(_, v)| **v).map(|(i, _)| i.to_string()).collect();
        ui.label(RichText::new(format!("{} {}", tr("À 1 :", "Set:"), if on.is_empty() { tr("aucun", "none").to_string() } else { on.join(", ") })).small().color(style::pal().mute));
    });
}

/// Compact strip for the exchange table. `editable`: bigger cells, and the second value is the bit
/// that was clicked (bit 0 = least significant).
pub fn strip(ui: &mut Ui, logical: u64, bits: u32, editable: bool) -> (egui::Response, Option<u32>) {
    let (w, h, gap, bgap) = if editable { (11.0, 12.0, 2.0, 5.0) } else { (7.0, 12.0, 1.5, 4.0) };
    let per_row = bits.min(16) as usize;
    let rows = (bits as usize).div_ceil(per_row);
    let row_w = per_row as f32 * w + (per_row - 1) as f32 * gap + ((per_row - 1) / 8) as f32 * (bgap - gap);
    let (rect, resp) = ui.allocate_exact_size(vec2(row_w, rows as f32 * (h + 3.0) - 3.0), Sense::click());
    let at = |r: usize, c: usize| Rect::from_min_size(pos2(rect.left() + c as f32 * (w + gap) + (c / 8) as f32 * (bgap - gap), rect.top() + r as f32 * (h + 3.0)), vec2(w, h));
    let number = |r: usize, c: usize| bits as usize - 1 - (r * per_row + c);
    // half the gap around a cell still counts for it
    let pointed = resp.hover_pos().filter(|_| editable).and_then(|p| (0..rows).flat_map(|r| (0..per_row).map(move |c| (r, c))).find(|&(r, c)| at(r, c).expand(1.0).contains(p)).map(|(r, c)| (r, c, number(r, c))));
    if ui.is_rect_visible(rect) {
        let p = style::pal();
        for r in 0..rows {
            for c in 0..per_row {
                let on = logical >> number(r, c) & 1 == 1;
                let cr = at(r, c);
                if on {
                    ui.painter().extend(gel_shapes(cr, 2.0, Look::vivid(on_color())));
                } else {
                    ui.painter().rect(cr, CornerRadius::same(2), p.surface, Stroke::new(1.0, p.field_line), StrokeKind::Inside);
                }
                if pointed.is_some_and(|x| (x.0, x.1) == (r, c)) {
                    ui.painter().rect_stroke(cr.expand(1.0), CornerRadius::same(3), Stroke::new(1.5, p.accent), StrokeKind::Outside);
                }
            }
        }
    }
    let act = regbee::conv::active_bits(logical, bits);
    let list = if act.is_empty() { tr("aucun", "none").to_string() } else { act.iter().map(|b| b.to_string()).collect::<Vec<_>>().join(", ") };
    let bit = pointed.map(|x| x.2 as u32);
    let hint = match bit {
        Some(n) => format!("Bit {n} = {} · {}", logical >> n & 1, tr("cliquer pour le basculer", "click to toggle it")),
        None if editable => tr("Clique sur un bit pour le basculer", "Click a bit to toggle it").to_string(),
        None => tr("Cliquer pour le détail", "Click for details").to_string(),
    };
    let clicked = bit.filter(|_| resp.clicked());
    (resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(format!("{} {list}\n{hint}", tr("Bits à 1 :", "Bits set:"))), clicked)
}
