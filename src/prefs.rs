//! Préférences de l'application (langue, thème), enregistrées à côté de la sauvegarde automatique.
use crate::project::Project;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Langue de l'interface.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    #[default]
    Fr,
    En,
}

static ENGLISH: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Langue des messages produits par la bibliothèque (réglée par l'interface ; le terminal reste en français).
pub fn set_lang(l: Lang) {
    ENGLISH.store(l == Lang::En, std::sync::atomic::Ordering::Relaxed);
}

/// Message français ou anglais selon la langue courante.
pub fn tr(fr: &'static str, en: &'static str) -> &'static str {
    if ENGLISH.load(std::sync::atomic::Ordering::Relaxed) { en } else { fr }
}

impl Lang {
    /// Choisit le texte français ou anglais.
    pub fn pick<'a>(self, fr: &'a str, en: &'a str) -> &'a str {
        match self {
            Lang::Fr => fr,
            Lang::En => en,
        }
    }

    /// Langue du système (« fr… » → français, sinon anglais).
    pub fn from_system() -> Lang {
        let v = ["LC_ALL", "LC_MESSAGES", "LANG", "LANGUAGE"].iter().filter_map(|k| std::env::var(k).ok()).find(|v| !v.is_empty());
        match v {
            Some(l) if l.to_lowercase().starts_with("fr") => Lang::Fr,
            Some(_) => Lang::En,
            None => Lang::Fr,
        }
    }
}

/// Thème : automatique (suit le système), clair ou sombre.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    Auto,
    Light,
    Dark,
}

/// Mode d'affichage de la table : Simplifié (l'essentiel), Expert (tout), Personnalisé (colonnes au choix).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum UiMode {
    Simple,
    #[default]
    Expert,
    Custom,
}

/// Colonnes optionnelles de la table (nom, valeur et état sont toujours affichés).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Cols {
    pub zone: bool,
    pub addr: bool,
    /// Type, taille et ordre des octets
    pub fmt: bool,
    /// Coefficient et décalage
    pub scale: bool,
    pub unit: bool,
    pub raw: bool,
}

impl Default for Cols {
    fn default() -> Self {
        Cols { zone: false, addr: true, fmt: true, scale: false, unit: true, raw: false }
    }
}

impl Cols {
    pub const ALL: Cols = Cols { zone: true, addr: true, fmt: true, scale: true, unit: true, raw: true };
}

fn yes() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Prefs {
    pub lang: Lang,
    pub theme: Theme,
    /// Notation des adresses dans les tables (Auto / Décimal / Hex / Modicon).
    #[serde(default)]
    pub addr_mode: crate::address::AddrMode,
    #[serde(default)]
    pub ui_mode: UiMode,
    /// Colonnes cochées en mode Personnalisé.
    #[serde(default)]
    pub custom_cols: Cols,
    /// Masque automatiquement les colonnes sans information (coef./décalage, unité, brut).
    #[serde(default = "yes")]
    pub hide_empty: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs { lang: Lang::from_system(), theme: Theme::Auto, addr_mode: Default::default(), ui_mode: UiMode::Expert, custom_cols: Cols::default(), hide_empty: true }
    }
}

impl Prefs {
    fn path() -> Option<PathBuf> {
        Project::config_dir().map(|d| d.join("preferences.json"))
    }

    /// Lit les préférences ; valeurs par défaut si le fichier manque ou est illisible.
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
    fn json_aller_retour() {
        let p = Prefs { lang: Lang::En, theme: Theme::Dark, ..Prefs::default() };
        let t = serde_json::to_string(&p).unwrap();
        assert!(t.starts_with(r#"{"lang":"en","theme":"dark","addr_mode":"auto","ui_mode":"expert""#), "{t}");
        let q: Prefs = serde_json::from_str(&t).unwrap();
        assert_eq!((q.lang, q.theme, q.hide_empty), (Lang::En, Theme::Dark, true));
    }

    #[test]
    fn ancien_fichier_sans_mode_adresse() {
        let q: Prefs = serde_json::from_str(r#"{"lang":"fr","theme":"light"}"#).unwrap();
        assert_eq!(q.addr_mode, crate::address::AddrMode::Auto);
        assert_eq!(q.ui_mode, UiMode::Expert);
        assert!(q.hide_empty, "colonnes vides masquées par défaut");
        assert_eq!(q.custom_cols, Cols::default());
    }

    #[test]
    fn pick_choisit_la_langue() {
        assert_eq!(Lang::Fr.pick("a", "b"), "a");
        assert_eq!(Lang::En.pick("a", "b"), "b");
    }
}
