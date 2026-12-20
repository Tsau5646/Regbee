//! OS windows: every Regbee window opens as a real OS window that can be moved out of the main
//! window (second screen, side by side with another program…).
//!
//! `OsWindow` mirrors the `egui::Window` builder (`new`, `open`, `resizable`, `default_width`,
//! `show`…). When the platform cannot open several windows (some Linux desktops), egui falls back
//! to an embedded window.
//!
//! An OS window does not fit its content by itself: for fixed-size windows (dialogs), the height
//! is measured every frame and the window follows its content.

use crate::aqua::AquaUi;
use eframe::egui::{self, Id, Ui, ViewportBuilder, ViewportClass, ViewportCommand, ViewportId};

pub struct OsWindow<'a> {
    title: String,
    id: Id,
    open: Option<&'a mut bool>,
    resizable: bool,
    width: f32,
    height: Option<f32>,
    scroll: bool,
}

/// Offset of the first window from the main window's corner.
const OFFSET: egui::Vec2 = egui::vec2(60.0, 70.0);
/// Inner margin of the windows (added to the content measurements).
const MARGIN: f32 = 14.0;
/// Offset between two windows opened one after the other.
const CASCADE: f32 = 32.0;
/// Minimum height. A fixed-size window asks for at least this much, otherwise the OS (Windows)
/// keeps it taller than asked and the resize request is sent again every frame.
const MIN_H: f32 = 80.0;

impl<'a> OsWindow<'a> {
    pub fn new(title: impl Into<String>) -> Self {
        let title = title.into();
        Self { id: Id::unique(("oswin", title.as_str())), title, open: None, resizable: true, width: 460.0, height: None, scroll: true }
    }

    /// Stable id when the title changes (translated title, row name…); otherwise the OS window would
    /// be closed and reopened on every title change.
    pub fn id_salt(mut self, salt: &'static str) -> Self {
        self.id = Id::unique(("oswin", salt));
        self
    }

    /// Set to `false` when the window is closed (window button or ✕).
    pub fn open(mut self, open: &'a mut bool) -> Self {
        self.open = Some(open);
        self
    }

    /// Resizable window (otherwise its height follows its content).
    pub fn resizable(mut self, r: bool) -> Self {
        self.resizable = r;
        self
    }

    /// Scroll area around the content (resizable windows). Turn it off for content that handles its
    /// own height (a list with its own scrolling).
    pub fn scroll(mut self, s: bool) -> Self {
        self.scroll = s;
        self
    }

    pub fn default_width(mut self, w: f32) -> Self {
        self.width = w;
        self
    }

    pub fn default_size(mut self, s: [f32; 2]) -> Self {
        self.width = s[0];
        self.height = Some(s[1]);
        self
    }

    /// Shows the window; `None` if it has just been closed.
    pub fn show<R>(self, ctx: &egui::Context, add: impl FnOnce(&mut Ui) -> R) -> Option<R> {
        let Self { title, id, open, resizable, width, height, scroll } = self;
        if open.as_deref() == Some(&false) {
            return None;
        }
        let vid = ViewportId(id);
        // First opening near the main window; afterwards the window stays where the user put it (the
        // stored position no longer changes, so egui does not apply it again).
        // Read the main window BEFORE `data_mut`: nested context locks deadlock the app.
        let main = ctx.input(|i| i.viewport().outer_rect).map(|r| r.min).unwrap_or(egui::pos2(80.0, 80.0));
        // Each new window is offset (cascade) so it does not exactly cover the previous one.
        let pos = ctx.data_mut(|d| {
            if let Some(p) = d.get_temp::<egui::Pos2>(id.with("pos")) {
                return p;
            }
            let n: u32 = d.get_temp(Id::unique("oswin_cascade")).unwrap_or(0);
            d.insert_temp(Id::unique("oswin_cascade"), n + 1);
            let p = main + OFFSET + egui::Vec2::splat(CASCADE * (n % 8) as f32);
            d.insert_temp(id.with("pos"), p);
            p
        });
        let start_h = height.unwrap_or(if resizable { 560.0 } else { 200.0 });
        let builder = ViewportBuilder::default()
            .with_title(&title)
            .with_inner_size([width, start_h])
            .with_min_inner_size([240.0, MIN_H])
            .with_position(pos)
            .with_resizable(resizable);

        let mut add = Some(add);
        let mut closed = false;
        let out = ctx.show_viewport_immediate(vid, builder, |ui, class| {
            let add = add.take()?;
            if class == ViewportClass::EmbeddedWindow {
                // Fallback: embedded window (egui already opened it), with a button to close it.
                let r = add(ui);
                ui.separator();
                if ui.gel("×").clicked() {
                    closed = true;
                }
                return Some(r);
            }
            if ui.ctx().input(|i| i.viewport().close_requested()) {
                closed = true;
            }
            let frame = egui::Frame::central_panel(ui.style()).inner_margin(MARGIN);
            let r = egui::CentralPanel::default().frame(frame).show(ui, |ui| {
                if resizable && !scroll {
                    add(ui)
                } else if resizable {
                    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, add).inner
                } else {
                    let top = ui.min_rect().top();
                    let r = add(ui);
                    // The height follows the content: resize when it differs by more than one pixel.
                    let want = ui.min_rect().bottom() - top + 2.0 * MARGIN;
                    let have = ui.ctx().input(|i| i.viewport().inner_rect.map(|r| r.height())).unwrap_or(want);
                    if (want - have).abs() > 1.0 {
                        ui.ctx().send_viewport_cmd(ViewportCommand::InnerSize(egui::vec2(width, want.max(MIN_H))));
                    }
                    r
                }
            });
            Some(r.inner)
        });
        if closed {
            if let Some(o) = open {
                *o = false;
            }
            return None;
        }
        out
    }
}
