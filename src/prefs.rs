//! Application preferences (language, theme, table display), stored next to the autosave.
use crate::project::Project;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// UI language.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    #[default]
    Fr,
    En,
}

static ENGLISH: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Language of the messages produced by the library.
pub fn set_lang(l: Lang) {
    ENGLISH.store(l == Lang::En, std::sync::atomic::Ordering::Relaxed);
}

/// French or English text, depending on the current language.
pub fn tr(fr: &'static str, en: &'static str) -> &'static str {
    if ENGLISH.load(std::sync::atomic::Ordering::Relaxed) { en } else { fr }
}

/// Colon before a value: " :" in French (space before the colon), ":" in English.
pub fn colon() -> &'static str {
    tr(" :", ":")
}

/// A name in quotes: « name » in French, “name” in English.
pub fn quoted(s: impl std::fmt::Display) -> String {
    if ENGLISH.load(std::sync::atomic::Ordering::Relaxed) { format!("“{s}”") } else { format!("« {s} »") }
}

impl Lang {
    /// Picks the French or English text.
    pub fn pick<'a>(self, fr: &'a str, en: &'a str) -> &'a str {
        match self {
            Lang::Fr => fr,
            Lang::En => en,
        }
    }

    /// System language: French if the preferred locale starts with "fr", English otherwise.
    pub fn from_system() -> Lang {
        // Uses the OS setting on macOS and Windows: apps started from the Finder or the
        // Start menu have no LANG variable.
        match sys_locale::get_locale() {
            Some(l) if l.to_lowercase().starts_with("fr") => Lang::Fr,
            Some(_) => Lang::En,
            None => Lang::Fr,
        }
    }
}

/// Appearance: follows the system, or always light, or always dark. "auto", "light" and "dark" are
/// also understood by the older versions, which had "aqua" (the default) and "graphite".
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    #[serde(rename = "auto", alias = "aqua")]
    System,
    Light,
    #[serde(alias = "graphite")]
    Dark,
}

/// Table display: Simple (essentials), Expert (everything), Custom (chosen columns).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum UiMode {
    #[default]
    Simple,
    Expert,
    Custom,
}

/// Optional table columns (name, value and status are always shown).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Cols {
    pub zone: bool,
    pub addr: bool,
    /// Type, size and byte order
    pub fmt: bool,
    /// Scale and offset
    pub scale: bool,
    pub unit: bool,
    pub raw: bool,
    /// Curve of the values read
    #[serde(default = "yes")]
    pub trend: bool,
    #[serde(default)]
    pub group: bool,
}

impl Default for Cols {
    fn default() -> Self {
        Cols { zone: false, addr: true, fmt: true, scale: false, unit: true, raw: false, trend: true, group: false }
    }
}

impl Cols {
    pub const ALL: Cols = Cols { zone: true, addr: true, fmt: true, scale: true, unit: true, raw: true, trend: true, group: true };
}

fn yes() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Prefs {
    pub lang: Lang,
    pub theme: Theme,
    /// Address notation in tables (Auto / Decimal / Hex / Modicon).
    #[serde(default)]
    pub addr_mode: crate::address::AddrMode,
    #[serde(default)]
    pub ui_mode: UiMode,
    /// Columns shown in Custom mode.
    #[serde(default)]
    pub custom_cols: Cols,
    /// Hide columns that carry no information (scale/offset, unit, raw).
    #[serde(default = "yes")]
    pub hide_empty: bool,
    /// Show the screens planned by the roadmap (examples only, nothing is sent).
    #[serde(default)]
    pub preview: bool,
    /// Simple / Expert / Custom buttons above the table.
    #[serde(default = "yes")]
    pub mode_buttons: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs { lang: Lang::from_system(), theme: Theme::System, addr_mode: Default::default(), ui_mode: UiMode::Simple, custom_cols: Cols::default(), hide_empty: true, preview: false, mode_buttons: true }
    }
}

impl Prefs {
    fn path() -> Option<PathBuf> {
        Project::config_dir().map(|d| d.join("preferences.json"))
    }

    /// Defaults when the file is missing or unreadable.
    pub fn load() -> Prefs {
        Self::path().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    pub fn save(&self) {
        if let Some(p) = Self::path() {
            if let Some(d) = p.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            if let Ok(t) = serde_json::to_string_pretty(self) {
                let _ = std::fs::write(p, t);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_round_trip() {
        let p = Prefs { lang: Lang::En, theme: Theme::Dark, ..Prefs::default() };
        let t = serde_json::to_string(&p).unwrap();
        assert!(t.starts_with(r#"{"lang":"en","theme":"dark","addr_mode":"auto","ui_mode":"simple""#), "{t}");
        let q: Prefs = serde_json::from_str(&t).unwrap();
        assert_eq!((q.lang, q.theme, q.hide_empty), (Lang::En, Theme::Dark, true));
    }

    #[test]
    fn old_file_without_address_mode() {
        let q: Prefs = serde_json::from_str(r#"{"lang":"fr","theme":"light"}"#).unwrap();
        assert_eq!(q.addr_mode, crate::address::AddrMode::Auto);
        assert_eq!(q.ui_mode, UiMode::Simple);
        assert!(q.hide_empty, "empty columns hidden by default");
        assert_eq!(q.custom_cols, Cols::default());
        assert_eq!(q.theme, Theme::Light);
        let d: Prefs = serde_json::from_str(r#"{"lang":"fr","theme":"dark"}"#).unwrap();
        assert_eq!(d.theme, Theme::Dark);
        let theme = |t: &str| serde_json::from_str::<Prefs>(&format!(r#"{{"lang":"fr","theme":"{t}"}}"#)).unwrap().theme;
        assert_eq!(theme("aqua"), Theme::System, "the former default now follows the system");
        assert_eq!(theme("graphite"), Theme::Dark);
    }

    #[test]
    fn pick_selects_the_language() {
        assert_eq!(Lang::Fr.pick("a", "b"), "a");
        assert_eq!(Lang::En.pick("a", "b"), "b");
    }
}
