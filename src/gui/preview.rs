//! Screens planned by the roadmap: library (0.4), link diagnostics (0.5), simulator (0.6).
//! They show where these features would live, with made-up examples: nothing is read, sent or
//! saved. Hidden unless "Roadmap preview" is ticked in the View menu. Each one is meant to be
//! replaced by the real screen.

use crate::aqua::{self, AquaUi, Gel};
use crate::style;
use eframe::egui::{self, RichText};
use regbee::prefs::Lang;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Page {
    /// The device selected in the list (the real screen).
    #[default]
    Device,
    Library,
    Diagnostic,
    Simulator,
}

impl Page {
    pub fn title(self, lang: Lang) -> &'static str {
        match self {
            Page::Device => "",
            Page::Library => lang.pick("Bibliothèque", "Library"),
            Page::Diagnostic => lang.pick("Diagnostic de liaison", "Link diagnostics"),
            Page::Simulator => lang.pick("Simulateur", "Simulator"),
        }
    }

    /// Short name, for the sidebar.
    pub fn short(self, lang: Lang) -> &'static str {
        if self == Page::Diagnostic { lang.pick("Diagnostic", "Diagnostics") } else { self.title(lang) }
    }

    fn version(self) -> &'static str {
        match self {
            Page::Device => "",
            Page::Library => "0.4.0",
            Page::Diagnostic => "0.5.0",
            Page::Simulator => "0.6.0",
        }
    }
}

pub struct State {
    search: String,
    picked: usize,
    values: Vec<f64>,
}

impl Default for State {
    fn default() -> Self {
        Self { search: String::new(), picked: 0, values: ROWS.iter().map(|r| r.5).collect() }
    }
}

/// (name in French, in English, address, format, unit, typical value, tested)
type Row = (&'static str, &'static str, u16, &'static str, &'static str, f64, bool);
const ROWS: [Row; 6] = [
    ("Mot d'état", "Status word", 0, "uint16 · bits", "", 39.0, true),
    ("Fréquence de sortie", "Output frequency", 1, "uint16", "Hz", 48.5, true),
    ("Courant moteur", "Motor current", 2, "uint16", "A", 8.4, true),
    ("Couple", "Torque", 3, "int16", "%", 61.0, true),
    ("Température radiateur", "Heatsink temperature", 4, "int16", "°C", 42.0, false),
    ("Compteur d'énergie", "Energy counter", 10, "float32 CDAB", "kWh", 1284.6, false),
];

/// (name, maker, 0 = personal, 1 = official, 2 = official and tested)
const PROFILES: [(&str, &str, u8); 4] = [("Variateur VX-200", "Exemple A", 2), ("Compteur EM-3", "Exemple B", 1), ("Régulateur RT-10", "Exemple C", 1), ("Pompe P1 atelier", "", 0)];

pub fn show(ui: &mut egui::Ui, page: Page, st: &mut State, lang: Lang) {
    let p = style::pal();
    egui::Frame::new().fill(p.surface.lerp_to_gamma(p.warn, 0.12)).corner_radius(p.r).inner_margin(egui::Margin::symmetric(10, 6)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new(format!("{} {}. {}", lang.pick("Aperçu de la version", "Preview of version"), page.version(), lang.pick("Exemples inventés : rien n'est lu, envoyé ni enregistré.", "Made-up examples: nothing is read, sent or saved."))).color(p.warn));
    });
    ui.add_space(6.0);
    ui.heading(page.title(lang));
    ui.add_space(4.0);
    match page {
        Page::Device => {}
        Page::Library => library(ui, st, lang),
        Page::Diagnostic => diagnostic(ui, lang),
        Page::Simulator => simulator(ui, st, lang),
    }
}

/// A button of the future screen: visible, but greyed out.
fn later(ui: &mut egui::Ui, b: Gel) {
    ui.add_enabled(false, b);
}

fn status(ui: &mut egui::Ui, level: u8, lang: Lang) {
    let p = style::pal();
    match level {
        2 => aqua::pill(ui, lang.pick("Officiel testé", "Official, tested"), p.ok),
        1 => aqua::pill(ui, lang.pick("Officiel", "Official"), p.info),
        _ => aqua::pill(ui, lang.pick("Personnel", "Personal"), p.mute),
    };
}

fn card<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let p = style::pal();
    egui::Frame::new().fill(p.surface).stroke(egui::Stroke::new(1.0, p.line)).corner_radius(p.r_card).inner_margin(egui::Margin::same(14)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui)
    }).inner
}

fn rows(ui: &mut egui::Ui, st: &mut State, lang: Lang, simulated: bool) {
    let p = style::pal();
    egui::Grid::new(("preview_rows", simulated)).num_columns(5).spacing([20.0, 7.0]).striped(true).show(ui, |ui| {
        let last = if simulated { lang.pick("Valeur simulée", "Simulated value") } else { lang.pick("Valeur typique", "Typical value") };
        for h in [lang.pick("Nom", "Name"), lang.pick("Adresse", "Address"), "Format", last, if simulated { "" } else { lang.pick("Essai", "Test") }] {
            ui.label(RichText::new(h).size(12.0).family(style::semibold()).color(p.mute));
        }
        ui.end_row();
        for (r, v) in ROWS.iter().zip(&mut st.values) {
            ui.label(lang.pick(r.0, r.1));
            ui.label(RichText::new(r.2.to_string()).monospace());
            ui.label(RichText::new(r.3).color(p.mute));
            if simulated {
                ui.add(egui::DragValue::new(v).speed(0.1).suffix(if r.4.is_empty() { String::new() } else { format!(" {}", r.4) }));
                ui.label("");
            } else {
                ui.label(format!("{} {}", r.5, r.4));
                if r.6 {
                    style::status_text(ui, "✔", p.ok, lang.pick("testée", "tested"), false);
                } else {
                    ui.label(RichText::new(lang.pick("à tester", "to be tested")).color(p.mute));
                }
            }
            ui.end_row();
        }
    });
}

fn library(ui: &mut egui::Ui, st: &mut State, lang: Lang) {
    let p = style::pal();
    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::singleline(&mut st.search).align(egui::Align2::LEFT_CENTER).hint_text(lang.pick("Fabricant, modèle, nom…", "Maker, model, name…")).desired_width(260.0));
        later(ui, Gel::new(lang.pick("Importer…", "Import…")));
        later(ui, Gel::new(lang.pick("Vérifier les mises à jour", "Check for updates")));
    });
    ui.add_space(8.0);
    let height = ui.available_height();
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(egui::vec2(260.0, height), egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.set_width(260.0);
            let search = st.search.trim().to_lowercase();
            for (i, (name, maker, level)) in PROFILES.iter().enumerate() {
                if !format!("{name} {maker}").to_lowercase().contains(&search) {
                    continue;
                }
                let on = st.picked == i;
                let r = egui::Frame::new().fill(if on { p.sel } else { p.bg }).corner_radius(p.r).inner_margin(egui::Margin::symmetric(10, 7)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.add(egui::Label::new(RichText::new(*name).family(style::semibold())).selectable(false));
                    ui.horizontal(|ui| {
                        status(ui, *level, lang);
                        ui.add(egui::Label::new(RichText::new(*maker).small().color(p.mute)).selectable(false));
                    });
                });
                if ui.interact(r.response.rect, ui.scope_id().with(i), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    st.picked = i;
                }
            }
        });
        ui.vertical(|ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                let (name, maker, level) = PROFILES[st.picked];
                card(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.heading(name);
                        status(ui, level, lang);
                    });
                    ui.horizontal_wrapped(|ui| {
                        later(ui, Gel::new(lang.pick("Appliquer à un appareil…", "Apply to a device…")).primary());
                        later(ui, Gel::new(lang.pick("Simuler cet équipement", "Simulate this device")));
                    });
                    ui.add_space(6.0);
                    egui::Grid::new("preview_sheet").num_columns(2).spacing([20.0, 5.0]).show(ui, |ui| {
                        for (k, v) in [
                            (lang.pick("Fabricant", "Maker"), if maker.is_empty() { "—" } else { maker }),
                            ("Firmware", "2.x"),
                            (lang.pick("Document", "Document"), lang.pick("Manuel Modbus, réf. EX-0001, révision C", "Modbus manual, ref. EX-0001, revision C")),
                            (lang.pick("Liaison", "Link"), lang.pick("RTU, 19200 bauds, 8E1, esclave 1", "RTU, 19200 baud, 8E1, slave 1")),
                        ] {
                            ui.label(RichText::new(k).color(p.mute));
                            ui.label(v);
                            ui.end_row();
                        }
                    });
                    ui.add_space(10.0);
                    rows(ui, st, lang, false);
                });
            });
        });
    });
}

fn diagnostic(ui: &mut egui::Ui, lang: Lang) {
    let p = style::pal();
    ui.label(RichText::new(lang.pick("Tu réponds à quelques questions, Regbee essaie en lecture seule, puis dit ce qu'il sait et ce qu'il suppose.", "You answer a few questions, Regbee tries read-only requests, then says what it knows and what it supposes.")).color(p.mute));
    ui.add_space(8.0);
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.set_max_width(760.0);
        card(ui, |ui| {
            ui.label(RichText::new(lang.pick("1. Ta situation", "1. Your situation")).family(style::semibold()));
            egui::Grid::new("preview_questions").num_columns(2).spacing([20.0, 5.0]).show(ui, |ui| {
                for (q, a) in [
                    (lang.pick("Liaison", "Link"), lang.pick("Passerelle TCP vers RTU, 192.168.1.30", "TCP to RTU gateway, 192.168.1.30")),
                    (lang.pick("Un autre maître est-il branché sur le bus ?", "Is another master connected to the bus?"), lang.pick("Je ne sais pas", "I don't know")),
                    (lang.pick("L'appareil a-t-il déjà répondu ?", "Has the device answered before?"), lang.pick("Oui, avant un changement de câble", "Yes, before a cable was changed")),
                ] {
                    ui.label(RichText::new(q).color(p.mute));
                    ui.label(a);
                    ui.end_row();
                }
            });
        });
        ui.add_space(8.0);
        card(ui, |ui| {
            ui.label(RichText::new(lang.pick("2. Essais, en lecture seule", "2. Tries, read-only")).family(style::semibold()));
            style::status_wrapped(ui, "!", p.warn, lang.pick("Un autre maître est peut-être actif : les essais peuvent perturber ses échanges. Arrête-le si tu peux.", "Another master may be active: the tries can disturb its exchanges. Stop it if you can."));
            aqua::progress(ui, 1.0, false, ui.available_width());
            ui.label(RichText::new(lang.pick("8 combinaisons courantes essayées sur 8, 42 requêtes, 0 écriture", "8 usual combinations out of 8 tried, 42 requests, 0 writes")).small().color(p.mute));
        });
        ui.add_space(8.0);
        card(ui, |ui| {
            ui.label(RichText::new(lang.pick("3. Verdict", "3. Verdict")).family(style::semibold()));
            for (icon, color, title, items) in [
                ("✔", p.ok, lang.pick("Certain", "Certain"), [
                    lang.pick("La passerelle répond en 4 ms sur le port 502.", "The gateway answers in 4 ms on port 502."),
                    lang.pick("Elle renvoie l'exception 0B : l'esclave 5 ne lui répond pas.", "It returns exception 0B: slave 5 does not answer it."),
                ]),
                ("i", p.info, lang.pick("Probable", "Likely"), [
                    lang.pick("Le problème est entre la passerelle et l'appareil, pas sur le réseau.", "The problem is between the gateway and the device, not on the network."),
                    lang.pick("La vitesse ou la parité de la passerelle ne correspond plus.", "The speed or parity of the gateway no longer matches."),
                ]),
                ("!", p.warn, lang.pick("À vérifier à la main", "To check by hand"), [
                    lang.pick("Fils A et B : une inversion est possible, un logiciel ne peut pas la constater.", "Wires A and B: they may be swapped, software cannot tell."),
                    lang.pick("Résistance de fin de ligne et alimentation de l'appareil.", "End-of-line resistor and power supply of the device."),
                ]),
            ] {
                ui.add_space(6.0);
                style::status_text(ui, icon, color, title, true);
                for t in items {
                    ui.horizontal(|ui| {
                        ui.add_space(20.0);
                        ui.add(egui::Label::new(t).wrap());
                    });
                }
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                later(ui, Gel::new(lang.pick("Copier le verdict", "Copy the verdict")));
                later(ui, Gel::new(lang.pick("Recommencer", "Start again")));
            });
        });
    });
}

fn simulator(ui: &mut egui::Ui, st: &mut State, lang: Lang) {
    let p = style::pal();
    ui.label(RichText::new(lang.pick("Regbee se fait passer pour un équipement : change une valeur à la main, l'autre maître la lit.", "Regbee plays the part of a device: change a value by hand, the other master reads it.")).color(p.mute));
    ui.add_space(8.0);
    ui.horizontal_wrapped(|ui| {
        later(ui, Gel::new(lang.pick("▶ Démarrer", "▶ Start")).primary());
        later(ui, Gel::new(lang.pick("Partir d'un profil…", "Start from a profile…")));
        later(ui, Gel::new(lang.pick("+ Registre", "+ Register")));
    });
    ui.add_space(8.0);
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.set_max_width(760.0);
        card(ui, |ui| {
            egui::Grid::new("preview_sim").num_columns(2).spacing([20.0, 7.0]).show(ui, |ui| {
                ui.label(RichText::new(lang.pick("Écoute", "Listening")).color(p.mute));
                ui.horizontal(|ui| {
                    ui.add_enabled_ui(false, |ui| {
                        ui.choice_label(true, lang.pick("cette machine seulement", "this computer only"));
                        ui.choice_label(false, lang.pick("tout le réseau", "the whole network"));
                    });
                });
                ui.end_row();
                ui.label(RichText::new(lang.pick("Adresse", "Address")).color(p.mute));
                ui.label(RichText::new(lang.pick("127.0.0.1, port 5020, esclave 1", "127.0.0.1, port 5020, slave 1")));
                ui.end_row();
                ui.label(RichText::new(lang.pick("Équipement", "Device")).color(p.mute));
                ui.label("Variateur VX-200");
                ui.end_row();
            });
        });
        ui.add_space(8.0);
        card(ui, |ui| rows(ui, st, lang, true));
    });
}
