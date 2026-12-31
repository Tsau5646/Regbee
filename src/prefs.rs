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

/// Aqua (blue accent) or Graphite (grey accent). Older values still load:
/// "auto" and "light" become Aqua, "dark" becomes Graphite.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    #[serde(alias = "auto", alias = "light")]
    Aqua,
    #[serde(alias = "dark")]
    Graphite,
}

/// Table display: Simple (essentials), Expert (everything), Custom (chosen columns).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum UiMode {
    Simple,
    #[default]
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
}

impl Default for Cols {
    fn default() -> Self {
        Cols { zone: false, addr: true, fmt: true, scale: false, unit: true, raw: false, trend: true }
    }
}

impl Cols {
    pub const ALL: Cols = Cols { zone: true, addr: true, fmt: true, scale: true, unit: true, raw: true, trend: true };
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
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs { lang: Lang::from_system(), theme: Theme::Aqua, addr_mode: Default::default(), ui_mode: UiMode::Expert, custom_cols: Cols::default(), hide_empty: true }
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
        let p = Prefs { lang: Lang::En, theme: Theme::Graphite, ..Prefs::default() };
        let t = serde_json::to_string(&p).unwrap();
        assert!(t.starts_with(r#"{"lang":"en","theme":"graphite","addr_mode":"auto","ui_mode":"expert""#), "{t}");
        let q: Prefs = serde_json::from_str(&t).unwrap();
        assert_eq!((q.lang, q.theme, q.hide_empty), (Lang::En, Theme::Graphite, true));
    }

    #[test]
    fn old_file_without_address_mode() {
        let q: Prefs = serde_json::from_str(r#"{"lang":"fr","theme":"light"}"#).unwrap();
        assert_eq!(q.addr_mode, crate::address::AddrMode::Auto);
        assert_eq!(q.ui_mode, UiMode::Expert);
        assert!(q.hide_empty, "empty columns hidden by default");
        assert_eq!(q.custom_cols, Cols::default());
        assert_eq!(q.theme, Theme::Aqua, "the old light theme becomes Aqua");
        let d: Prefs = serde_json::from_str(r#"{"lang":"fr","theme":"dark"}"#).unwrap();
        assert_eq!(d.theme, Theme::Graphite, "the old dark theme becomes Graphite");
    }

    #[test]
    fn pick_selects_the_language() {
        assert_eq!(Lang::Fr.pick("a", "b"), "a");
        assert_eq!(Lang::En.pick("a", "b"), "b");
    }
}
