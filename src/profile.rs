//! Device profiles: a register table with its metadata, stored as one JSON file per device model
//! in a library shared by every project.

use crate::prefs::{colon, tr};
use crate::project::{Device, Group, Project, Template};
use crate::verify::{Check, Plan};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Value of the `format` field: tells a profile apart from a project or a read plan.
pub const PROFILE_FORMAT: &str = "regbee-profile";
/// Current version of the profile file format.
pub const PROFILE_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub format: String,
    pub version: u32,
    pub name: String,
    #[serde(default)]
    pub manufacturer: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub firmware: String,
    /// Where the addresses come from (manual reference and revision…).
    #[serde(default)]
    pub source: String,
    /// Addresses are wire addresses (first register = 0), as in projects.
    pub rows: Vec<Check>,
    #[serde(default)]
    pub groups: Vec<Group>,
}

/// What applying a profile to a table would do.
#[derive(Debug, Default, PartialEq)]
pub struct Preview {
    pub added: Vec<Check>,
    /// Rows already in the table (same zone, address and format).
    pub skipped: Vec<Check>,
}

fn same_register(a: &Check, b: &Check) -> bool {
    a.zone == b.zone && a.address == b.address && a.format == b.format && a.single_bit() == b.single_bit()
}

impl Profile {
    pub fn new(name: &str, rows: Vec<Check>, groups: Vec<Group>) -> Profile {
        Profile {
            format: PROFILE_FORMAT.into(),
            version: PROFILE_VERSION,
            name: name.trim().to_string(),
            manufacturer: String::new(),
            model: String::new(),
            firmware: String::new(),
            source: String::new(),
            rows,
            groups,
        }
    }

    /// Profile of a device table, with the groups its rows use.
    pub fn from_device(name: &str, d: &Device) -> Profile {
        let groups = d.groups.iter().filter(|g| d.table.iter().any(|c| c.group == g.name)).cloned().collect();
        Profile::new(name, d.table.clone(), groups)
    }

    /// Table template saved in a project by Regbee 0.2 (it has no group colours).
    pub fn from_template(t: &Template) -> Profile {
        Profile::new(&t.name, t.rows.clone(), vec![])
    }

    pub fn parse(text: &str) -> Result<Profile, String> {
        let invalid = |e: String| format!("{} {e}", tr("profil invalide :", "invalid profile:"));
        let v: serde_json::Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| invalid(e.to_string()))?;
        if v.get("format").and_then(|f| f.as_str()) != Some(PROFILE_FORMAT) {
            return Err(invalid(tr("ce fichier n'est pas un profil Regbee", "this file is not a Regbee profile").into()));
        }
        let version = v.get("version").and_then(|n| n.as_u64()).unwrap_or(0);
        if version > PROFILE_VERSION as u64 {
            return Err(invalid(format!("{} ({version})", tr("créé par une version plus récente de Regbee", "made by a newer version of Regbee"))));
        }
        let p: Profile = serde_json::from_value(v).map_err(|e| invalid(e.to_string()))?;
        if p.name.trim().is_empty() {
            return Err(invalid(tr("nom manquant", "missing name").into()));
        }
        if p.rows.is_empty() {
            return Err(invalid(tr("aucune ligne", "no row").into()));
        }
        Ok(p)
    }

    pub fn load(path: &Path) -> Result<Profile, String> {
        let s = std::fs::read_to_string(path).map_err(|e| format!("{} {}{} {e}", tr("lecture de", "reading"), path.display(), colon()))?;
        Profile::parse(&s)
    }

    /// Atomic write (temporary file, then rename).
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let err = |e: std::io::Error| format!("{} {}{} {e}", tr("écriture de", "writing"), path.display(), colon());
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(err)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(self).map_err(|e| e.to_string())?).map_err(err)?;
        std::fs::rename(&tmp, path).map_err(err)
    }

    pub fn preview(&self, table: &[Check]) -> Preview {
        let mut p = Preview::default();
        for r in &self.rows {
            // Compared with the table as it is: two rows of the profile may share a register.
            if table.iter().any(|c| same_register(c, r)) {
                p.skipped.push(r.clone());
            } else {
                p.added.push(r.clone());
            }
        }
        p
    }

    /// Adds the missing rows and their groups. A group that already exists keeps its colour.
    pub fn apply(&self, d: &mut Device) -> Preview {
        let p = self.preview(&d.table);
        for g in &self.groups {
            if p.added.iter().any(|c| c.group == g.name) && !d.groups.iter().any(|x| x.name == g.name) {
                d.groups.push(g.clone());
            }
        }
        d.table.extend(p.added.iter().cloned());
        p
    }

    /// Does the search text match the name, manufacturer or model?
    pub fn matches(&self, search: &str) -> bool {
        let hay = format!("{} {} {}", self.name, self.manufacturer, self.model).to_lowercase();
        search.to_lowercase().split_whitespace().all(|w| hay.contains(w))
    }

    fn file_stem(&self) -> String {
        let raw = [&self.manufacturer, &self.model, &self.name].iter().map(|s| s.trim()).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
        let mut out = String::new();
        for c in raw.to_lowercase().chars().take(60) {
            if c.is_alphanumeric() {
                out.push(c);
            } else if !out.ends_with('-') && !out.is_empty() {
                out.push('-');
            }
        }
        let out = out.trim_end_matches('-').to_string();
        // names Windows refuses as file names
        let reserved = matches!(out.as_str(), "con" | "prn" | "aux" | "nul") || (out.len() == 4 && (out.starts_with("com") || out.starts_with("lpt")));
        match out.as_str() {
            "" => "profile".into(),
            _ if reserved => format!("{out}-profile"),
            _ => out,
        }
    }

    /// Same device model: the same name, manufacturer and model.
    pub fn same_identity(&self, o: &Profile) -> bool {
        let k = |p: &Profile| [&p.name, &p.manufacturer, &p.model].map(|s| s.trim().to_lowercase());
        k(self) == k(o)
    }
}

/// Folder of the profile library.
pub fn library_dir() -> Option<PathBuf> {
    Project::config_dir().map(|d| d.join("profiles"))
}

#[derive(Debug, Default)]
pub struct Library {
    pub profiles: Vec<(PathBuf, Profile)>,
    /// Unreadable files, with the reason.
    pub errors: Vec<(PathBuf, String)>,
}

impl Library {
    /// Reads every `.json` file of the folder (a missing folder is an empty library).
    pub fn read(dir: &Path) -> Library {
        let mut lib = Library::default();
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = e.path();
            if path.extension().is_some_and(|x| x.eq_ignore_ascii_case("json")) {
                match Profile::load(&path) {
                    Ok(p) => lib.profiles.push((path, p)),
                    Err(err) => lib.errors.push((path, err)),
                }
            }
        }
        lib.profiles.sort_by_cached_key(|(path, p)| (p.name.to_lowercase(), path.clone()));
        lib.errors.sort();
        lib
    }

    pub fn find(&self, p: &Profile) -> Option<&Path> {
        self.profiles.iter().find(|(_, x)| x.same_identity(p)).map(|(path, _)| path.as_path())
    }
}

/// Stores a profile in the library. A profile with the same identity is replaced; another file
/// is never overwritten.
pub fn store(dir: &Path, p: &Profile) -> Result<PathBuf, String> {
    let path = match Library::read(dir).find(p) {
        Some(existing) => existing.to_path_buf(),
        None => {
            let stem = p.file_stem();
            let mut path = dir.join(format!("{stem}.json"));
            let mut n = 2;
            while path.exists() {
                path = dir.join(format!("{stem}-{n}.json"));
                n += 1;
            }
            path
        }
    };
    p.save(&path)?;
    Ok(path)
}

/// Read plan of `regbee verify`: a plan (`checks`) or a device profile.
pub fn parse_plan(text: &str) -> Result<Plan, String> {
    let text = text.trim_start_matches('\u{feff}');
    let v: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    if v.get("format").and_then(|f| f.as_str()) == Some(PROFILE_FORMAT) {
        return Profile::parse(text).map(|p| Plan { checks: p.rows });
    }
    serde_json::from_value(v).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decode::DataFormat;

    fn row(name: &str, address: u16, format: &str, group: &str) -> Check {
        serde_json::from_str(&format!(r#"{{"name":"{name}","address":{address},"format":"{format}","group":"{group}"}}"#)).unwrap()
    }

    fn device() -> Device {
        let mut p = Project::default();
        p.add_device("d".into(), Default::default(), None, false);
        p.devices.remove(0)
    }

    fn group(name: &str, c: u8) -> Group {
        Group { name: name.into(), color: [c, c, c] }
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("regbee-profile-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn keeps_only_the_groups_in_use() {
        let mut d = device();
        d.table = vec![row("V", 0, "f32", "Mesures")];
        d.groups = vec![group("Mesures", 1), group("Vide", 2)];
        let p = Profile::from_device(" Compteur ", &d);
        assert_eq!((p.name.as_str(), p.groups), ("Compteur", vec![group("Mesures", 1)]));
    }

    #[test]
    fn apply_adds_missing_rows_and_groups() {
        let mut d = device();
        d.table = vec![row("mine", 0, "u16", "")];
        d.groups = vec![group("A", 9)];
        let p = Profile::new("p", vec![row("same", 0, "u16", "B"), row("hi", 1, "u8hi", "A"), row("lo", 1, "u8lo", "C")], vec![group("A", 1), group("B", 2), group("C", 3)]);
        let done = p.apply(&mut d);
        assert_eq!((done.added.len(), done.skipped.len()), (2, 1));
        assert_eq!(d.table.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["mine", "hi", "lo"]);
        // "A" keeps the colour of the table; "B" only had a skipped row
        assert_eq!(d.groups, vec![group("A", 9), group("C", 3)]);
        assert_eq!(d.table[2].format, DataFormat::U8Lo);
        assert!(p.apply(&mut d).added.is_empty(), "applying twice adds nothing");
    }

    #[test]
    fn refuses_other_files() {
        for bad in [r#"{"devices":[]}"#, r#"{"checks":[]}"#, "not json", r#"{"format":"regbee-profile","version":1,"name":"x","rows":[]}"#, r#"{"format":"regbee-profile","version":1,"name":" ","rows":[{"name":"a","address":0,"format":"u16"}]}"#] {
            assert!(Profile::parse(bad).is_err(), "{bad}");
        }
        let newer = r#"{"format":"regbee-profile","version":2,"name":"x","rows":[{"name":"a","address":0,"format":"u16"}]}"#;
        assert!(Profile::parse(newer).unwrap_err().contains("(2)"));
    }

    #[test]
    fn library_store_replace_and_errors() {
        let dir = tmp("lib");
        assert!(Library::read(&dir).profiles.is_empty(), "missing folder = empty library");
        let mut a = Profile::new("Compteur / étage 1", vec![row("a", 0, "u16", "")], vec![]);
        a.manufacturer = "ACME".into();
        let path = store(&dir, &a).unwrap();
        assert_eq!(path.file_name().unwrap().to_str().unwrap(), "acme-compteur-étage-1.json");
        // same identity: replaced in place
        a.rows.push(row("b", 1, "u16", ""));
        assert_eq!(store(&dir, &a).unwrap(), path);
        // same file name, another profile: not overwritten
        let mut b = a.clone();
        b.name = "Compteur étage 1".into();
        assert_ne!(store(&dir, &b).unwrap(), path);
        std::fs::write(dir.join("broken.json"), "{").unwrap();
        let lib = Library::read(&dir);
        assert_eq!((lib.profiles.len(), lib.errors.len()), (2, 1));
        assert_eq!(Profile::load(&path).unwrap(), a);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn file_names_and_search() {
        assert_eq!(Profile::new("CON", vec![], vec![]).file_stem(), "con-profile");
        assert_eq!(Profile::new("../..", vec![], vec![]).file_stem(), "profile");
        let mut p = Profile::new("Table", vec![], vec![]);
        p.model = "PM5560".into();
        assert!(p.matches("pm55 tab") && p.matches("") && !p.matches("variateur"));
    }

    #[test]
    fn plan_or_profile() {
        let plan = parse_plan(r#"{"checks":[{"name":"a","address":1,"format":"u16"}]}"#).unwrap();
        assert_eq!(plan.checks.len(), 1);
        let p = Profile::new("x", vec![row("a", 3, "f32", "")], vec![]);
        let plan = parse_plan(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(plan.checks[0].address, 3);
        // a plan with an extra "format" key was accepted before profiles existed
        assert!(parse_plan(r#"{"format":"other","checks":[]}"#).is_ok());
    }
}
