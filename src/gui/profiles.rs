//! Device profiles window: the library shared by every project, applying a profile to the
//! selected device, import / export, and saving a table as a profile.

use crate::aqua::{AquaUi, Gel};
use crate::oswin::OsWindow;
use eframe::egui::{self, RichText};
use regbee::prefs::{quoted, Lang};
use regbee::profile::{library_dir, store, Library, Profile};
use regbee::project::{Device, Template};
use std::path::PathBuf;

#[derive(Default)]
pub struct State {
    open: bool,
    library: Library,
    search: String,
    /// Profile waiting for confirmation before being applied.
    applying: Option<Profile>,
    deleting: Option<PathBuf>,
    /// Imported profile that would replace one of the library.
    replacing: Option<Profile>,
    /// "Save as profile" dialog.
    saving: Option<Profile>,
    message: String,
}

pub enum Action {
    Apply(Profile),
    /// Removes a table template saved in the project.
    DeleteTemplate(usize),
    Status(String),
}

impl State {
    pub fn open(&mut self) {
        self.open = true;
        self.applying = None;
        self.deleting = None;
        self.replacing = None;
        self.message.clear();
        self.reload();
    }

    pub fn save_table(&mut self, p: Profile) {
        self.reload();
        self.saving = Some(p);
    }

    fn reload(&mut self) {
        self.library = library_dir().map(|d| Library::read(&d)).unwrap_or_default();
    }

    /// Stores in the library and says what happened.
    fn store(&mut self, p: &Profile, lang: Lang) -> String {
        let r = match library_dir() {
            Some(d) => store(&d, p).map(|_| ()),
            None => Err(lang.pick("dossier de configuration introuvable", "configuration folder not found").into()),
        };
        self.reload();
        match r {
            Ok(()) => format!("{} {} {}.", lang.pick("Profil", "Profile"), quoted(&p.name), lang.pick("enregistré dans la bibliothèque", "saved to the library")),
            Err(e) => format!("{} {e}", lang.pick("Enregistrement impossible :", "Cannot save:")),
        }
    }

    pub fn show(&mut self, ctx: &egui::Context, device: Option<&Device>, templates: &[Template], lang: Lang) -> Vec<Action> {
        let mut out = vec![];
        if self.saving.is_some() {
            self.save_dialog(ctx, lang, &mut out);
        }
        if self.open {
            self.library_window(ctx, device, templates, lang, &mut out);
        }
        out
    }

    fn save_dialog(&mut self, ctx: &egui::Context, lang: Lang, out: &mut Vec<Action>) {
        let Some(mut p) = self.saving.take() else { return };
        let (mut keep, mut save, mut win_open) = (true, false, true);
        let replaces = self.library.find(&p).is_some();
        OsWindow::new(lang.pick("Enregistrer comme profil", "Save as profile")).id_salt("profile_save").open(&mut win_open).resizable(false).show(ctx, |ui| {
            egui::Grid::new("profile_fields").num_columns(2).show(ui, |ui| {
                for (label, hint, value) in [
                    (lang.pick("Nom", "Name"), "", &mut p.name),
                    (lang.pick("Fabricant", "Manufacturer"), "", &mut p.manufacturer),
                    (lang.pick("Modèle", "Model"), "", &mut p.model),
                    ("Firmware", "", &mut p.firmware),
                    (lang.pick("Source", "Source"), lang.pick("manuel, référence, révision", "manual, reference, revision"), &mut p.source),
                ] {
                    ui.label(label);
                    ui.add(egui::TextEdit::singleline(value).align(egui::Align2::LEFT_CENTER).hint_text(hint).desired_width(280.0));
                    ui.end_row();
                }
            });
            ui.label(RichText::new(format!("{} {}", p.rows.len(), lang.pick("ligne(s)", "row(s)"))).color(crate::style::mute()));
            if replaces {
                ui.label(RichText::new(lang.pick("Un profil de même nom, fabricant et modèle existe : il sera remplacé.", "A profile with the same name, manufacturer and model exists: it will be replaced.")).color(crate::style::warn()));
            }
            ui.horizontal(|ui| {
                let label = if replaces { lang.pick("Remplacer", "Replace") } else { lang.pick("Enregistrer", "Save") };
                save = ui.add_enabled(!p.name.trim().is_empty(), Gel::new(label).primary()).clicked();
                if ui.gel(lang.pick("Annuler", "Cancel")).clicked() {
                    keep = false;
                }
            });
        });
        if save {
            p.name = p.name.trim().to_string();
            let m = self.store(&p, lang);
            out.push(Action::Status(m));
        } else if keep && win_open {
            // closing the window means "Cancel"
            self.saving = Some(p);
        }
    }

    fn library_window(&mut self, ctx: &egui::Context, device: Option<&Device>, templates: &[Template], lang: Lang, out: &mut Vec<Action>) {
        let mut open = true;
        let (mut import, mut export, mut delete, mut copy) = (false, None, None, None);
        OsWindow::new(lang.pick("Profils d'équipements", "Device profiles")).id_salt("profiles").open(&mut open).default_size([640.0, 520.0]).show(ctx, |ui| {
            if let Some(p) = self.applying.clone() {
                self.confirm_apply(ui, &p, device, lang, out);
                return;
            }
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.search).align(egui::Align2::LEFT_CENTER).hint_text(lang.pick("Rechercher…", "Search…")).desired_width(220.0));
                import = ui.gel(lang.pick("Importer…", "Import…")).clicked();
            });
            if let Some(p) = self.replacing.clone() {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(format!("{} {}", quoted(&p.name), lang.pick("existe déjà dans la bibliothèque.", "is already in the library."))).color(crate::style::warn()));
                    if ui.gel(lang.pick("Remplacer", "Replace")).clicked() {
                        self.message = self.store(&p, lang);
                        self.replacing = None;
                    }
                    if ui.gel(lang.pick("Annuler", "Cancel")).clicked() {
                        self.replacing = None;
                    }
                });
            }
            if !self.message.is_empty() {
                ui.label(&self.message);
            }
            ui.separator();
            if self.library.profiles.is_empty() {
                ui.label(RichText::new(lang.pick("Bibliothèque vide. Depuis un appareil : + Ajouter des lignes > Enregistrer cette table comme profil, ou importe un fichier.", "Empty library. From a device: + Add rows > Save this table as a profile, or import a file.")).color(crate::style::mute()));
            }
            for (path, p) in self.library.profiles.iter().filter(|(_, p)| p.matches(&self.search)) {
                ui.horizontal(|ui| {
                    ui.strong(&p.name);
                    let about = [p.manufacturer.as_str(), &p.model, &p.firmware].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" · ");
                    ui.label(RichText::new(format!("{about}  ({} {})", p.rows.len(), lang.pick("ligne(s)", "row(s)"))).color(crate::style::mute()));
                });
                if !p.source.is_empty() {
                    ui.label(RichText::new(format!("{} {}", lang.pick("Source :", "Source:"), p.source)).small().color(crate::style::mute()));
                }
                ui.horizontal(|ui| {
                    if ui.add_enabled(device.is_some(), Gel::new(lang.pick("Appliquer…", "Apply…")).small()).clicked() {
                        self.applying = Some(p.clone());
                    }
                    if ui.gel_small(lang.pick("Exporter…", "Export…")).clicked() {
                        export = Some(p.clone());
                    }
                    if self.deleting.as_ref() == Some(path) {
                        if ui.add(Gel::new(lang.pick("Confirmer la suppression", "Confirm deletion")).small().stop()).clicked() {
                            delete = Some(path.clone());
                        }
                        if ui.gel_small(lang.pick("Annuler", "Cancel")).clicked() {
                            self.deleting = None;
                        }
                    } else if ui.gel_small(lang.pick("Supprimer", "Delete")).clicked() {
                        self.deleting = Some(path.clone());
                    }
                });
                ui.separator();
            }
            for (path, e) in &self.library.errors {
                ui.label(RichText::new(format!("{}: {e}", path.file_name().unwrap_or_default().to_string_lossy())).color(crate::style::bad()));
            }
            if !templates.is_empty() {
                ui.add_space(6.0);
                ui.strong(lang.pick("Modèles de ce projet (versions précédentes)", "Templates of this project (earlier versions)"));
                for (i, t) in templates.iter().enumerate() {
                    ui.horizontal(|ui| {
                        ui.label(format!("{} ({} {})", t.name, t.rows.len(), lang.pick("ligne(s)", "row(s)")));
                        if ui.add_enabled(device.is_some(), Gel::new(lang.pick("Appliquer…", "Apply…")).small()).clicked() {
                            self.applying = Some(Profile::from_template(t));
                        }
                        if ui.gel_small(lang.pick("Copier dans la bibliothèque", "Copy to the library")).clicked() {
                            copy = Some(Profile::from_template(t));
                        }
                        if ui.gel_small("×").clicked() {
                            out.push(Action::DeleteTemplate(i));
                        }
                    });
                }
            }
            if let Some(d) = library_dir() {
                ui.add_space(6.0);
                ui.label(RichText::new(format!("{} {}", lang.pick("Dossier :", "Folder:"), d.display())).small().color(crate::style::mute()));
            }
        });
        // File dialogs are opened outside the window's closure.
        if import {
            self.import(lang);
        }
        if let Some(p) = copy {
            // an existing profile is only replaced after confirmation
            if self.library.find(&p).is_some() {
                self.replacing = Some(p);
            } else {
                self.message = self.store(&p, lang);
            }
        }
        if let Some(p) = export {
            let name = format!("{}.regbee-profile.json", p.name.replace(['/', '\\', ':'], "-"));
            if let Some(path) = rfd::FileDialog::new().add_filter(lang.pick("Profil Regbee", "Regbee profile"), &["json"]).set_file_name(name).save_file() {
                self.message = match p.save(&path) {
                    Ok(()) => format!("{} {}", lang.pick("Profil exporté :", "Profile exported:"), path.display()),
                    Err(e) => e,
                };
            }
        }
        if let Some(path) = delete {
            if let Err(e) = std::fs::remove_file(&path) {
                self.message = format!("{} {e}", lang.pick("Suppression impossible :", "Cannot delete:"));
            }
            self.deleting = None;
            self.reload();
        }
        self.open = open;
    }

    fn import(&mut self, lang: Lang) {
        let Some(path) = rfd::FileDialog::new().add_filter(lang.pick("Profil Regbee", "Regbee profile"), &["json"]).pick_file() else { return };
        self.reload();
        match Profile::load(&path) {
            Ok(p) if self.library.find(&p).is_some() => {
                self.message.clear();
                self.replacing = Some(p);
            }
            Ok(p) => self.message = self.store(&p, lang),
            Err(e) => self.message = e,
        }
    }

    fn confirm_apply(&mut self, ui: &mut egui::Ui, p: &Profile, device: Option<&Device>, lang: Lang, out: &mut Vec<Action>) {
        let Some(d) = device else {
            self.applying = None;
            return;
        };
        let pre = p.preview(&d.table);
        ui.strong(format!("{} {} {} {}", lang.pick("Appliquer", "Apply"), quoted(&p.name), lang.pick("à", "to"), quoted(&d.name)));
        ui.label(format!("{} {}", pre.added.len(), lang.pick("ligne(s) seront ajoutées.", "row(s) will be added.")));
        if !pre.skipped.is_empty() {
            ui.label(format!("{} {}", pre.skipped.len(), lang.pick("ligne(s) ignorées, déjà dans la table (même zone, adresse et format) :", "row(s) skipped, already in the table (same zone, address and format):")));
            for r in &pre.skipped {
                ui.label(RichText::new(format!("  {} · {} {}", r.name, r.zone, u32::from(r.address) + u32::from(d.conn.address_base.min(1)))).color(crate::style::mute()));
            }
        }
        ui.horizontal(|ui| {
            if ui.add_enabled(!pre.added.is_empty(), Gel::new(lang.pick("Ajouter les lignes", "Add the rows")).primary()).clicked() {
                out.push(Action::Apply(p.clone()));
                self.applying = None;
                self.message.clear();
            }
            if ui.gel(lang.pick("Retour", "Back")).clicked() {
                self.applying = None;
            }
        });
    }
}
