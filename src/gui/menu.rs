//! Menus of the app, described once: drawn in the window on Windows and Linux, handed to the
//! system menu bar (top of the screen) on macOS.
use crate::aqua::Gel;
use eframe::egui::containers::menu::{MenuConfig, SubMenuButton};
use eframe::egui::{self, KeyboardShortcut};
use regbee::address::AddrMode;
use regbee::prefs::{Cols, Lang, Prefs, Theme, UiMode};

/// Columns that can be picked for the Custom mode.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Column {
    Unit,
    Trend,
    Address,
    Zone,
    Format,
    Scale,
    Group,
    Raw,
}

impl Column {
    pub fn flag(self, c: &mut Cols) -> &mut bool {
        match self {
            Column::Unit => &mut c.unit,
            Column::Trend => &mut c.trend,
            Column::Address => &mut c.addr,
            Column::Zone => &mut c.zone,
            Column::Format => &mut c.fmt,
            Column::Scale => &mut c.scale,
            Column::Group => &mut c.group,
            Column::Raw => &mut c.raw,
        }
    }
}

/// What a menu item does.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Cmd {
    NewDevice,
    Scan,
    NewProject,
    Open,
    SaveAs,
    Report,
    ExportCsv,
    Quit,
    ImportCsv,
    DeleteDevice,
    DeviceList,
    Addresses(AddrMode),
    Mode(UiMode),
    Column(Column),
    ModeButtons,
    HideEmpty,
    ResetWidths,
    Look(Theme),
    Language(Lang),
    Preview,
    ReadOnce,
    Live,
    WriteOff,
    CheckAll,
    Journal,
    Compare,
    CompareClear,
    Decoder,
    Profiles,
    Help,
    Keys,
    About,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Item {
    pub cmd: Cmd,
    pub label: &'static str,
    pub key: Option<KeyboardShortcut>,
    pub enabled: bool,
    /// Some: an option, with a tick when it is on
    pub check: Option<bool>,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Entry {
    Item(Item),
    Sub(&'static str, Vec<Entry>),
    Line,
}

pub struct Menu {
    pub title: &'static str,
    pub entries: Vec<Entry>,
}

/// State of the app the menus depend on.
#[derive(Clone, Copy, Default)]
pub struct State {
    pub device: bool,
    pub any_device: bool,
    pub live: bool,
    pub write_on: bool,
    pub side_open: bool,
    pub journal: bool,
    pub compare: bool,
}

/// `system`: menus for the macOS menu bar, where "About" and "Quit" belong to the app's own menu.
pub fn menus(p: &Prefs, s: &State, system: bool) -> Vec<Menu> {
    let t = |fr: &'static str, en: &'static str| p.lang.pick(fr, en);
    let item = |cmd, label| Item { cmd, label, key: None, enabled: true, check: None };
    let go = |cmd, label| Entry::Item(item(cmd, label));
    let key = |cmd, label, k: KeyboardShortcut| Entry::Item(Item { key: Some(k), ..item(cmd, label) });
    let when = |on: bool, e: Entry| match e {
        Entry::Item(i) => Entry::Item(Item { enabled: on, ..i }),
        e => e,
    };
    let tick = |on: bool, e: Entry| match e {
        Entry::Item(i) => Entry::Item(Item { check: Some(on), ..i }),
        e => e,
    };

    let mut file = vec![
        key(Cmd::NewDevice, t("Nouvel appareil…", "New device…"), crate::SC_NEW),
        go(Cmd::Scan, t("Scanner le réseau / le port série…", "Scan network / serial port…")),
        Entry::Line,
        go(Cmd::NewProject, t("Nouveau projet (liste vide)", "New project (empty list)")),
        key(Cmd::Open, t("Ouvrir un projet…", "Open a project…"), crate::SC_OPEN),
        key(Cmd::SaveAs, t("Enregistrer le projet sous…", "Save project as…"), crate::SC_SAVE),
        Entry::Line,
        when(s.device, key(Cmd::Report, t("Exporter un rapport (CSV, JSON, texte)…", "Export a report (CSV, JSON, text)…"), crate::SC_EXPORT)),
        when(s.device, go(Cmd::ExportCsv, t("Exporter la table de l'appareil (CSV)…", "Export the device table (CSV)…"))),
    ];
    if !system {
        file.extend([Entry::Line, key(Cmd::Quit, t("Quitter", "Quit"), crate::SC_QUIT)]);
    }
    let edit = vec![
        when(s.device, go(Cmd::ImportCsv, t("Importer une table (CSV)…", "Import a table (CSV)…"))),
        when(s.device, go(Cmd::DeleteDevice, t("Supprimer l'appareil sélectionné", "Delete the selected device"))),
    ];
    let addresses = [
        (AddrMode::Auto, "Auto (devine)", "Auto (guess)"),
        (AddrMode::Decimal, "Décimal", "Decimal"),
        (AddrMode::Hex, "Hexadécimal (0x…)", "Hexadecimal (0x…)"),
        (AddrMode::Modicon, "Modicon (40001…)", "Modicon (40001…)"),
        (AddrMode::Modicon6, "Modicon 6 chiffres (400001…)", "Modicon 6 digits (400001…)"),
    ];
    let columns = [
        (Column::Unit, "Unité à part", "Unit on its own"),
        (Column::Trend, "Tendance", "Trend"),
        (Column::Address, "Adresse", "Address"),
        (Column::Zone, "Zone", "Zone"),
        (Column::Format, "Format", "Format"),
        (Column::Scale, "Coef. et décalage", "Scale and offset"),
        (Column::Group, "Groupe", "Group"),
        (Column::Raw, "Brut", "Raw"),
    ];
    let mut picked = p.custom_cols;
    let columns = columns.map(|(c, fr, en)| tick(*c.flag(&mut picked), go(Cmd::Column(c), t(fr, en)))).to_vec();
    let mut view = vec![tick(s.side_open, key(Cmd::DeviceList, t("Liste des appareils", "Device list"), crate::SC_SIDE)), Entry::Line];
    view.extend(MODES.map(|(m, fr, en, ..)| tick(p.ui_mode == m, go(Cmd::Mode(m), t(fr, en)))));
    view.extend([
        Entry::Sub(t("Colonnes du mode Perso", "Columns of the Custom mode"), columns),
        tick(p.mode_buttons, go(Cmd::ModeButtons, t("Boutons de mode au-dessus de la table", "Mode buttons above the table"))),
        Entry::Line,
        Entry::Sub(t("Adresses", "Addresses"), addresses.map(|(m, fr, en)| tick(p.addr_mode == m, go(Cmd::Addresses(m), t(fr, en)))).to_vec()),
        tick(p.hide_empty, go(Cmd::HideEmpty, t("Masquer les colonnes vides", "Hide empty columns"))),
        go(Cmd::ResetWidths, t("Réinitialiser la largeur des colonnes", "Reset column widths")),
        Entry::Line,
    ]);
    view.extend([(Theme::System, "Apparence : comme le système", "Appearance: same as the system"), (Theme::Light, "Apparence : claire", "Appearance: light"), (Theme::Dark, "Apparence : sombre", "Appearance: dark")].map(|(th, fr, en)| tick(p.theme == th, go(Cmd::Look(th), t(fr, en)))));
    view.push(Entry::Line);
    view.extend([(Lang::Fr, "Français"), (Lang::En, "English")].map(|(l, name)| tick(p.lang == l, go(Cmd::Language(l), name))));
    view.extend([Entry::Line, tick(p.preview, go(Cmd::Preview, t("Aperçu de la feuille de route (exemples)", "Roadmap preview (examples)")))]);
    let device = vec![
        when(s.device, key(Cmd::ReadOnce, t("Lire une fois", "Read once"), crate::SC_READ)),
        when(s.device, key(Cmd::Live, if s.live { t("Arrêter la vue en direct", "Stop the live view") } else { t("Vue en direct", "Live view") }, crate::SC_LIVE)),
        when(s.write_on, go(Cmd::WriteOff, t("Désactiver l'écriture pour cet appareil", "Disable writing for this device"))),
        when(s.any_device, go(Cmd::CheckAll, t("Vérifier tous les appareils", "Check all devices"))),
    ];
    let tools = vec![
        tick(s.journal, key(Cmd::Journal, t("Journal des échanges", "Exchange log"), crate::SC_JOURNAL)),
        go(Cmd::Compare, t("Comparer avant / après…", "Compare before / after…")),
        when(s.compare, go(Cmd::CompareClear, t("Vider la sélection de comparaison", "Clear comparison selection"))),
        Entry::Line,
        go(Cmd::Decoder, t("Décodeur de trame hexa", "Hex frame decoder")),
        go(Cmd::Profiles, t("Profils d'équipements", "Device profiles")),
    ];
    let mut help = vec![key(Cmd::Help, t("Documentation", "Documentation"), crate::SC_HELP), key(Cmd::Keys, t("Raccourcis clavier", "Keyboard shortcuts"), crate::SC_KEYS)];
    if !system {
        help.extend([Entry::Line, go(Cmd::About, t("À propos de Regbee", "About Regbee"))]);
    }
    [("Fichier", "File", file), ("Édition", "Edit", edit), ("Affichage", "View", view), ("Appareil", "Device", device), ("Outils", "Tools", tools), ("Aide", "Help", help)].map(|(fr, en, entries)| Menu { title: t(fr, en), entries }).into()
}

/// Table modes: name, and what each one shows.
pub const MODES: [(UiMode, &str, &str, &str, &str); 3] = [
    (UiMode::Simple, "Simple", "Simple", "L'essentiel : nom, valeur, tendance, adresse et format", "The essentials: name, value, trend, address and format"),
    (UiMode::Expert, "Expert", "Expert", "Toutes les colonnes, modifiables dans la table : zone, type, taille, ordre des octets, coefficient, brut…", "Every column, edited in the table: zone, type, size, byte order, scale, raw…"),
    (UiMode::Custom, "Perso", "Custom", "Tes colonnes : choisis-les dans Affichage › Colonnes du mode Perso", "Your columns: pick them in View › Columns of the Custom mode"),
];

/// The menus in the window; returns the item clicked.
pub fn bar(ui: &mut egui::Ui, menus: &[Menu]) -> Option<Cmd> {
    fn show(ui: &mut egui::Ui, entries: &[Entry], out: &mut Option<Cmd>) {
        for e in entries {
            match e {
                Entry::Line => {
                    ui.separator();
                }
                Entry::Sub(title, entries) => {
                    // several columns can be ticked in a row: that list stays open
                    let stay = matches!(entries.first(), Some(Entry::Item(Item { cmd: Cmd::Column(_), .. })));
                    let close = if stay { egui::PopupCloseBehavior::CloseOnClickOutside } else { egui::PopupCloseBehavior::CloseOnClick };
                    SubMenuButton::new(*title).config(MenuConfig::new().close_behavior(close)).ui(ui, |ui| show(ui, entries, out));
                }
                Entry::Item(i) => {
                    let mark = i.check.map_or("", |on| if on { "✓ " } else { "   " });
                    let mut b = Gel::new(format!("{mark}{}", i.label));
                    if let Some(k) = &i.key {
                        let quit = cfg!(windows) && i.cmd == Cmd::Quit;
                        b = b.shortcut_text(if quit { "Alt+F4".to_string() } else { crate::shortcut_text(ui.ctx(), k) });
                    }
                    if ui.add_enabled(i.enabled, b).clicked() {
                        *out = Some(i.cmd);
                        if !matches!(i.cmd, Cmd::Column(_)) {
                            ui.close();
                        }
                    }
                }
            }
        }
    }
    let mut out = None;
    for m in menus {
        ui.menu_button(m.title, |ui| show(ui, &m.entries, &mut out));
    }
    out
}

/// Menu bar at the top of the screen (macOS).
#[cfg(target_os = "macos")]
pub mod native {
    use super::*;
    use muda::accelerator::{Accelerator, Code, Modifiers, CMD_OR_CTRL};
    use muda::{CheckMenuItem, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
    use std::sync::mpsc::{channel, Receiver};

    enum Handle {
        Item(MenuItem),
        Check(CheckMenuItem),
    }

    pub struct MenuBar {
        // the system shows this menu for as long as it exists
        menu: Option<muda::Menu>,
        lang: Option<Lang>,
        items: Vec<(Item, Handle)>,
        clicks: Receiver<String>,
    }

    fn id(cmd: Cmd) -> String {
        format!("{cmd:?}")
    }

    fn accelerator(k: &KeyboardShortcut) -> Option<Accelerator> {
        use egui::Key;
        let code = match k.logical_key {
            Key::B => Code::KeyB,
            Key::E => Code::KeyE,
            Key::J => Code::KeyJ,
            Key::L => Code::KeyL,
            Key::N => Code::KeyN,
            Key::O => Code::KeyO,
            Key::Q => Code::KeyQ,
            Key::R => Code::KeyR,
            Key::S => Code::KeyS,
            Key::Slash => Code::Slash,
            Key::F1 => Code::F1,
            _ => return None,
        };
        Some(Accelerator::new(if k.modifiers.command { CMD_OR_CTRL } else { Modifiers::empty() }, code))
    }

    fn all(entries: &[Entry]) -> Vec<&Item> {
        entries
            .iter()
            .flat_map(|e| match e {
                Entry::Item(i) => vec![i],
                Entry::Sub(_, e) => all(e),
                Entry::Line => vec![],
            })
            .collect()
    }

    impl MenuBar {
        /// To be created on the main thread, once the app is running.
        pub fn new(ctx: &egui::Context) -> Self {
            let (tx, clicks) = channel();
            let ctx = ctx.clone();
            MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e: MenuEvent| {
                let _ = tx.send(e.id.0.clone());
                ctx.request_repaint();
            })));
            Self { menu: None, lang: None, items: Vec::new(), clicks }
        }

        /// Brings the menus up to date with the app, and returns the items clicked since last time.
        pub fn sync(&mut self, menus: &[Menu], lang: Lang) -> Vec<Cmd> {
            if self.lang != Some(lang) {
                // titles cannot all be changed in place: a new bar for a new language
                match self.build(menus, lang) {
                    Ok(menu) => {
                        menu.init_for_nsapp();
                        self.menu = Some(menu);
                    }
                    Err(e) => eprintln!("menu: {e}"),
                }
                self.lang = Some(lang);
            }
            let ids: Vec<String> = self.clicks.try_iter().collect();
            let now: Vec<&Item> = menus.iter().flat_map(|m| all(&m.entries)).collect();
            for (old, handle) in &mut self.items {
                let Some(new) = now.iter().find(|i| i.cmd == old.cmd) else { continue };
                match handle {
                    Handle::Item(h) => {
                        if old.label != new.label {
                            h.set_text(new.label);
                        }
                        if old.enabled != new.enabled {
                            h.set_enabled(new.enabled);
                        }
                    }
                    Handle::Check(h) => {
                        // the system flips the tick by itself when clicked
                        let on = new.check == Some(true);
                        if h.is_checked() != on {
                            h.set_checked(on);
                        }
                    }
                }
                *old = (*new).clone();
            }
            self.items.iter().map(|(i, _)| i.cmd).filter(|c| ids.contains(&id(*c))).collect()
        }

        fn add(&mut self, to: &Submenu, entries: &[Entry]) -> muda::Result<()> {
            for e in entries {
                match e {
                    Entry::Line => to.append(&PredefinedMenuItem::separator())?,
                    Entry::Sub(title, entries) => {
                        let sub = Submenu::new(title, true);
                        self.add(&sub, entries)?;
                        to.append(&sub)?;
                    }
                    Entry::Item(i) => {
                        let key = i.key.as_ref().and_then(accelerator);
                        let handle = match i.check {
                            Some(on) => {
                                let h = CheckMenuItem::with_id(id(i.cmd), i.label, i.enabled, on, key);
                                to.append(&h)?;
                                Handle::Check(h)
                            }
                            None => {
                                let h = MenuItem::with_id(id(i.cmd), i.label, i.enabled, key);
                                to.append(&h)?;
                                Handle::Item(h)
                            }
                        };
                        self.items.push((i.clone(), handle));
                    }
                }
            }
            Ok(())
        }

        fn build(&mut self, menus: &[Menu], lang: Lang) -> muda::Result<muda::Menu> {
            let t = |fr: &'static str, en: &'static str| lang.pick(fr, en);
            self.items.clear();
            let bar = muda::Menu::new();
            let line = PredefinedMenuItem::separator;
            let one = |cmd, label, key| Entry::Item(Item { cmd, label, key, enabled: true, check: None });
            let app = Submenu::new("Regbee", true);
            self.add(&app, &[one(Cmd::About, t("À propos de Regbee", "About Regbee"), None), Entry::Line])?;
            app.append_items(&[
                &PredefinedMenuItem::services(Some(t("Services", "Services"))),
                &line(),
                &PredefinedMenuItem::hide(Some(t("Masquer Regbee", "Hide Regbee"))),
                &PredefinedMenuItem::hide_others(Some(t("Masquer les autres", "Hide Others"))),
                &PredefinedMenuItem::show_all(Some(t("Tout afficher", "Show All"))),
            ])?;
            // Regbee's own "Quit" (not the system's): the window closes as with its red button
            self.add(&app, &[Entry::Line, one(Cmd::Quit, t("Quitter Regbee", "Quit Regbee"), Some(crate::SC_QUIT))])?;
            bar.append(&app)?;
            for (n, m) in menus.iter().enumerate() {
                let last = n + 1 == menus.len();
                if last {
                    let window = Submenu::new(t("Fenêtre", "Window"), true);
                    window.append_items(&[
                        &PredefinedMenuItem::minimize(Some(t("Placer dans le Dock", "Minimize"))),
                        &PredefinedMenuItem::maximize(Some(t("Réduire/agrandir", "Zoom"))),
                        &PredefinedMenuItem::fullscreen(Some(t("Plein écran", "Full Screen"))),
                        &line(),
                        &PredefinedMenuItem::bring_all_to_front(Some(t("Tout ramener au premier plan", "Bring All to Front"))),
                    ])?;
                    bar.append(&window)?;
                    window.set_as_windows_menu_for_nsapp();
                }
                let sub = Submenu::new(m.title, true);
                self.add(&sub, &m.entries)?;
                bar.append(&sub)?;
                if last {
                    sub.set_as_help_menu_for_nsapp();
                }
            }
            Ok(bar)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmds(entries: &[Entry]) -> Vec<Cmd> {
        entries
            .iter()
            .flat_map(|e| match e {
                Entry::Item(i) => vec![i.cmd],
                Entry::Sub(_, e) => cmds(e),
                Entry::Line => vec![],
            })
            .collect()
    }

    #[test]
    fn each_command_appears_once() {
        for system in [false, true] {
            let all: Vec<Cmd> = menus(&Prefs::default(), &State::default(), system).iter().flat_map(|m| cmds(&m.entries)).collect();
            for (n, c) in all.iter().enumerate() {
                assert!(!all[..n].contains(c), "{c:?} twice");
            }
            // in the macOS bar these two are in the app's own menu
            assert_eq!(all.contains(&Cmd::Quit), !system);
            assert_eq!(all.contains(&Cmd::About), !system);
        }
    }

    #[test]
    fn device_items_need_a_device() {
        let find = |s: &State| {
            menus(&Prefs::default(), s, false).into_iter().flat_map(|m| m.entries).find_map(|e| match e {
                Entry::Item(i) if i.cmd == Cmd::ReadOnce => Some(i.enabled),
                _ => None,
            })
        };
        assert_eq!(find(&State::default()), Some(false));
        assert_eq!(find(&State { device: true, ..Default::default() }), Some(true));
    }
}
