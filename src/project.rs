//! Inventaire d'appareils : liste, tables d'échange, modèles, import CSV, sauvegarde.

use crate::prefs::tr;
use crate::decode::{ByteOrder, DataFormat};
use crate::protocol::{Client, Error, FC_READ_HOLDING};
use crate::scan::Found;
use crate::transport::*;
use crate::verify::Check;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Version courante du format de fichier projet.
pub const FORMAT_VERSION: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Link {
    Tcp,
    RtuTcp,
    Serial,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Ok,
    Info,
    Warn,
    Bad,
}

#[derive(Debug, Clone)]
pub struct ConfigCheck {
    pub label: String,
    pub value: String,
    pub level: Level,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Conn {
    pub link: Link,
    pub host: String,
    pub port: u16,
    pub serial: String,
    pub baud: u32,
    pub parity: ParityArg,
    pub unit: u8,
    pub timeout_ms: u64,
    /// 0 = adresses sur le fil (défaut) ; 1 = numérotation du manuel, premier registre = n° 1.
    #[serde(default)]
    pub address_base: u8,
}

impl Default for Conn {
    fn default() -> Self {
        Self { link: Link::Tcp, host: "192.168.1.10".into(), port: 502, serial: String::new(), baud: 9600, parity: ParityArg::None, unit: 1, timeout_ms: 1000, address_base: 0 }
    }
}

impl Conn {
    pub fn connect(&self) -> Result<Client, String> {
        // Les adresses des tables sont toujours des adresses sur le fil (premier registre = 0).
        // `address_base` (0 ou 1) ne sert qu'à saisir et afficher les adresses dans l'interface.
        self.connect_raw()
    }

    fn connect_raw(&self) -> Result<Client, String> {
        let t = Duration::from_millis(self.timeout_ms.max(50));
        match self.link {
            Link::Tcp | Link::RtuTcp => {
                let addr = resolve(&format!("{}:{}", self.host.trim(), self.port)).map_err(|e| e.to_string())?;
                let framing = if self.link == Link::Tcp { Framing::Tcp } else { Framing::RtuOverTcp };
                open_tcp_client(addr, framing, self.unit, t).map_err(|e| format!("{} : {e}", tr("connexion impossible", "connection failed")))
            }
            Link::Serial => open_serial_client(self.serial.trim(), self.baud, self.parity, 1, self.unit, t).map_err(|e| e.to_string()),
        }
    }

    pub fn label(&self) -> String {
        match self.link {
            Link::Tcp => format!("TCP {}:{} · {} {}", self.host, self.port, tr("esclave", "unit"), self.unit),
            Link::RtuTcp => format!("RTU/TCP {}:{} · {} {}", self.host, self.port, tr("esclave", "unit"), self.unit),
            Link::Serial => format!("{} {} 8{}1 · {} {}", self.serial, self.baud, self.parity.label(), tr("esclave", "unit"), self.unit),
        }
    }

    /// Deux connexions désignent-elles le même appareil ?
    pub fn same_target(&self, o: &Conn) -> bool {
        self.link == o.link
            && self.unit == o.unit
            && match self.link {
                Link::Serial => self.serial == o.serial,
                _ => self.host == o.host && self.port == o.port,
            }
    }

    /// Reprend les réglages d'un appareil trouvé par un scan.
    pub fn from_found(f: &Found) -> Conn {
        let mut c = Conn { unit: f.unit, ..Conn::default() };
        if f.transport == "rtu" {
            c.link = Link::Serial;
            if let Some((port, rest)) = f.target.split_once(" @ ") {
                c.serial = port.to_string();
                let mut it = rest.split_whitespace();
                c.baud = it.next().and_then(|b| b.parse().ok()).unwrap_or(9600);
                c.parity = match it.next().and_then(|s| s.chars().nth(1)) {
                    Some('E') => ParityArg::Even,
                    Some('O') => ParityArg::Odd,
                    _ => ParityArg::None,
                };
            }
        } else {
            c.link = if f.transport == "tcp" { Link::Tcp } else { Link::RtuTcp };
            if let Some((h, p)) = f.target.rsplit_once(':') {
                c.host = h.to_string();
                c.port = p.parse().unwrap_or(502);
            }
        }
        c
    }

    /// L'appareil répond-il ? (une réponse valide ou une exception Modbus prouve qu'il est là)
    /// Renvoie le temps de réponse en millisecondes.
    pub fn ping(&self) -> Result<f64, String> {
        let t = std::time::Instant::now();
        let mut c = self.connect()?;
        match c.read_regs(FC_READ_HOLDING, c.address_base, 1) {
            Ok(_) | Err(Error::Exception(_)) => Ok(t.elapsed().as_secs_f64() * 1000.0),
            Err(e) => Err(e.to_string()),
        }
    }

    /// Vérifie que les réglages sont cohérents (sans toucher au réseau).
    /// `serial_ports` : ports série actuellement détectés sur cet ordinateur.
    pub fn check(&self, serial_ports: &[String]) -> Vec<ConfigCheck> {
        use Level::*;
        let mut v = Vec::new();
        let mut add = |label: &str, value: String, level: Level, note: &str| v.push(ConfigCheck { label: label.into(), value, level, note: note.into() });
        let serial = self.link == Link::Serial;
        add(
            tr("Liaison", "Link"),
            match self.link {
                Link::Tcp => "Modbus TCP",
                Link::RtuTcp => tr("RTU sur TCP (passerelle)", "RTU over TCP (gateway)"),
                Link::Serial => tr("Série RTU (RS-485)", "Serial RTU (RS-485)"),
            }
            .into(),
            Ok,
            "",
        );
        if !serial {
            let h = self.host.trim();
            let looks_ip = !h.is_empty() && h.chars().all(|c| c.is_ascii_digit() || c == '.');
            if h.is_empty() {
                add(tr("Adresse", "Address"), "—".into(), Bad, tr("renseigne l'adresse IP ou le nom de l'appareil", "enter the IP address or the device name"));
            } else if h.parse::<std::net::IpAddr>().is_ok() {
                add(tr("Adresse IP", "IP address"), h.into(), Ok, "");
            } else if looks_ip {
                add(tr("Adresse IP", "IP address"), h.into(), Bad, tr("adresse IP invalide (4 nombres de 0 à 255)", "invalid IP address (4 numbers from 0 to 255)"));
            } else {
                add(tr("Hôte", "Host"), h.into(), Ok, tr("nom d'hôte, résolu à la connexion", "host name, resolved when connecting"));
            }
            if self.port == 502 {
                add("Port", "502".into(), Ok, tr("port Modbus standard", "standard Modbus port"));
            } else {
                add("Port", self.port.to_string(), Info, tr("différent de 502 : normal pour une passerelle, sinon à vérifier", "not 502: normal for a gateway, otherwise worth checking"));
            }
        } else {
            let p = self.serial.trim();
            if p.is_empty() {
                add(tr("Port série", "Serial port"), "—".into(), Bad, tr("choisis un port", "pick a port"));
            } else if serial_ports.iter().any(|x| x == p) {
                add(tr("Port série", "Serial port"), p.into(), Ok, tr("détecté sur cet ordinateur", "detected on this computer"));
            } else {
                add(tr("Port série", "Serial port"), p.into(), Bad, tr("non détecté : adaptateur branché ? driver installé ?", "not detected: adapter plugged in? driver installed?"));
            }
            if [1200, 2400, 4800, 9600, 19200, 38400, 57600, 115200].contains(&self.baud) {
                add(tr("Vitesse", "Speed"), format!("{} baud", self.baud), Ok, tr("doit être identique à celle de l'appareil", "must match the device"));
            } else {
                add(tr("Vitesse", "Speed"), format!("{} baud", self.baud), Warn, tr("vitesse inhabituelle", "unusual speed"));
            }
            let (txt, lvl, note) = match self.parity {
                ParityArg::Even => (tr("8E1 (parité paire)", "8E1 (even parity)"), Ok, tr("parité par défaut de la norme Modbus", "default parity of the Modbus standard")),
                ParityArg::Odd => (tr("8O1 (parité impaire)", "8O1 (odd parity)"), Ok, tr("à comparer avec l'appareil", "compare with the device")),
                ParityArg::None => (tr("8N1 (sans parité)", "8N1 (no parity)"), Info, tr("courant, mais la norme prévoit parité paire (ou 8N2) : à comparer avec l'appareil", "common, but the standard calls for even parity (or 8N2): compare with the device")),
            };
            add(tr("Format des octets", "Byte format"), txt.into(), lvl, note);
        }
        let u = self.unit;
        let (lvl, note) = match (serial, u) {
            (true, 1..=247) | (false, 1..=247) => (Ok, ""),
            (true, 0) => (Bad, tr("0 = diffusion (broadcast) : aucun esclave ne répond", "0 = broadcast: no slave answers")),
            (true, _) => (Bad, tr("248 à 255 sont réservés en série (valides : 1 à 247)", "248 to 255 are reserved on serial (valid: 1 to 247)")),
            (false, 0) | (false, 255) => (Info, tr("valeur souvent acceptée par les appareils Modbus TCP directs", "value often accepted by direct Modbus TCP devices")),
            (false, _) => (Warn, tr("hors de la plage 1 à 247", "outside the 1 to 247 range")),
        };
        add(tr("Adresse esclave", "Unit (slave) address"), u.to_string(), lvl, note);
        add(
            tr("Numérotation", "Numbering"),
            match self.address_base { 0 => tr("affichage à partir de 0 (adresse sur le fil)", "display starts at 0 (wire address)").into(), _ => tr("affichage à partir de 1 (comme un manuel)", "display starts at 1 (like a manual)").into() },
            Info,
            if self.address_base == 0 { tr("le registre n° 1 d'un manuel s'écrit 0 ici ; si les valeurs semblent décalées d'un cran, essaie « à partir de 1 », sinon teste N−1, N, N+1", "register no. 1 of a manual is written 0 here; if values seem off by one, try “starts at 1”, otherwise test N−1, N, N+1") } else { tr("le registre n° 1 du manuel s'écrit 1 ici (le fichier garde l'adresse sur le fil : 0)", "register no. 1 of the manual is written 1 here (the file keeps the wire address: 0)") },
        );
        if serial {
            // Une réponse de 125 registres fait ~260 octets de 11 bits.
            let min = (260.0 * 11.0 * 1000.0 / self.baud.max(1) as f64).ceil() as u64;
            if self.timeout_ms < min {
                add(tr("Délai de réponse", "Response timeout"), format!("{} ms", self.timeout_ms), Warn, &format!("{} ({} {min} ms)", tr("court pour une longue trame à cette vitesse", "short for a long frame at this speed"), tr("≥ conseillé :", "recommended ≥")));
            } else {
                add(tr("Délai de réponse", "Response timeout"), format!("{} ms", self.timeout_ms), Ok, "");
            }
        } else if self.timeout_ms < 100 {
            add(tr("Délai de réponse", "Response timeout"), format!("{} ms", self.timeout_ms), Warn, tr("très court : risque de faux « hors ligne »", "very short: risk of false “offline”"));
        } else {
            add(tr("Délai de réponse", "Response timeout"), format!("{} ms", self.timeout_ms), Ok, "");
        }
        v
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Device {
    pub id: u64,
    pub name: String,
    pub conn: Conn,
    /// Identification lue sur l'appareil (fabricant / modèle), si disponible.
    #[serde(default)]
    pub identity: Option<String>,
    #[serde(default)]
    pub notes: String,
    /// Détecté par un scan (et pas encore confirmé par une lecture de sa table).
    #[serde(default)]
    pub from_scan: bool,
    #[serde(default)]
    pub table: Vec<Check>,
    /// Groupes de lignes : un nom et une couleur, rien d'autre.
    #[serde(default)]
    pub groups: Vec<Group>,
}

/// Groupe de lignes d'une table : nom + couleur RGB.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Group {
    pub name: String,
    pub color: [u8; 3],
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Template {
    pub name: String,
    pub rows: Vec<Check>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Project {
    /// Version du format de fichier (2 = Regbee : coef/offset + groupes, sans valeur attendue).
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub devices: Vec<Device>,
    #[serde(default)]
    pub templates: Vec<Template>,
    #[serde(default)]
    pub next_id: u64,
}

impl Project {
    pub fn add_device(&mut self, name: String, conn: Conn, identity: Option<String>, from_scan: bool) -> u64 {
        self.next_id = self.next_id.max(self.devices.iter().map(|d| d.id + 1).max().unwrap_or(0)).max(1);
        let id = self.next_id;
        self.next_id += 1;
        self.devices.push(Device { id, name, conn, identity, notes: String::new(), from_scan, table: vec![], groups: vec![] });
        id
    }

    /// Ajoute un appareil trouvé par scan s'il n'est pas déjà dans la liste. Renvoie son id si ajouté.
    pub fn add_found(&mut self, f: &Found) -> Option<u64> {
        let conn = Conn::from_found(f);
        if self.devices.iter().any(|d| d.conn.same_target(&conn)) {
            return None;
        }
        let identity = f.device_id.as_ref().map(|v| v.iter().map(|o| o.value.clone()).collect::<Vec<_>>().join(" / ")).filter(|s| !s.is_empty());
        let name = identity.clone().unwrap_or_else(|| format!("{} {}", tr("Appareil", "Device"), self.devices.len() + 1));
        Some(self.add_device(name, conn, identity, true))
    }

    pub fn device(&self, id: u64) -> Option<&Device> {
        self.devices.iter().find(|d| d.id == id)
    }
    pub fn device_mut(&mut self, id: u64) -> Option<&mut Device> {
        self.devices.iter_mut().find(|d| d.id == id)
    }

    pub fn load(path: &Path) -> Result<Project, String> {
        let s = std::fs::read_to_string(path).map_err(|e| format!("lecture de {} : {e}", path.display()))?;
        serde_json::from_str(&s).map_err(|e| format!("fichier projet invalide : {e}"))
    }

    /// Écriture atomique (fichier temporaire puis renommage) pour ne jamais laisser un fichier à moitié écrit.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let tmp = path.with_extension("json.tmp");
        let mut out = self.clone();
        out.version = FORMAT_VERSION;
        std::fs::write(&tmp, serde_json::to_string_pretty(&out).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, path).map_err(|e| e.to_string())
    }

    /// Dossier de configuration propre à chaque système (sans le nom de l'application).
    fn config_base() -> Option<PathBuf> {
        if cfg!(target_os = "windows") {
            std::env::var_os("APPDATA").map(PathBuf::from)
        } else if cfg!(target_os = "macos") {
            std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support"))
        } else {
            std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        }
    }

    /// Dossier de configuration de Regbee (préférences, sauvegarde automatique).
    pub fn config_dir() -> Option<PathBuf> {
        Self::config_base().map(|b| b.join("regbee"))
    }

    /// Emplacement de la sauvegarde automatique. Si elle n'existe pas encore mais que
    /// l'ancienne (dossier « modbus-scout ») existe, on part de celle-ci.
    pub fn autosave_path() -> Option<PathBuf> {
        let new = Self::config_dir()?.join("projet.json");
        if !new.exists() {
            if let Some(old) = Self::config_base().map(|b| b.join("modbus-scout").join("projet.json")).filter(|p| p.exists()) {
                return Some(old);
            }
        }
        Some(new)
    }
}

// ------------------------------------------------------------------ import CSV

fn norm(s: &str) -> String {
    s.trim().trim_matches('"').to_lowercase().replace(['é', 'è', 'ê'], "e").replace(['à', 'â'], "a").replace(['_', '-', ' '], "")
}

fn parse_format(s: &str) -> Option<DataFormat> {
    Some(match norm(s).as_str() {
        "uint16" | "u16" | "word" | "uint" | "unsigned" | "unsigned16" => DataFormat::U16,
        "uint8hi" | "u8hi" | "u8h" | "uint8" | "byte" | "octetfort" => DataFormat::U8Hi,
        "uint8lo" | "u8lo" | "u8l" | "octetfaible" => DataFormat::U8Lo,
        "int8hi" | "i8hi" | "i8h" | "int8" => DataFormat::I8Hi,
        "int8lo" | "i8lo" | "i8l" => DataFormat::I8Lo,
        "int16" | "i16" | "short" | "int" | "signed" | "signed16" | "sint16" => DataFormat::I16,
        "uint32" | "u32" | "dword" | "unsigned32" | "udint" => DataFormat::U32,
        "int32" | "i32" | "long" | "signed32" | "dint" | "sint32" => DataFormat::I32,
        "uint64" | "u64" | "qword" => DataFormat::U64,
        "int64" | "i64" => DataFormat::I64,
        "float32" | "f32" | "float" | "real" | "single" | "real32" => DataFormat::F32,
        "float64" | "f64" | "double" | "real64" => DataFormat::F64,
        "ascii" | "string" | "text" | "texte" | "str" => DataFormat::Ascii,
        "hex" | "hexa" | "raw" | "brut" => DataFormat::Hex,
        _ => return None,
    })
}

fn parse_order(s: &str) -> Option<ByteOrder> {
    Some(match norm(s).as_str() {
        "abcd" | "bigendian" | "be" => ByteOrder::Abcd,
        "cdab" | "wordswap" | "littleendianwordswap" | "ws" => ByteOrder::Cdab,
        "badc" | "byteswap" | "bs" => ByteOrder::Badc,
        "dcba" | "littleendian" | "le" => ByteOrder::Dcba,
        _ => return None,
    })
}

/// Adresse Modicon à 6 chiffres : 400001 = holding 0, 300001 = input 0, 100001 = discrete 0.
/// Renvoie la zone et le décalage dans la zone (premier registre = 0).
pub fn modicon_6digit(n: u32) -> Option<(&'static str, u32)> {
    match n {
        400001..=499999 => Some(("holding", n - 400001)),
        300001..=399999 => Some(("input", n - 300001)),
        100001..=199999 => Some(("discrete", n - 100001)),
        _ => None,
    }
}

/// Zone + adresse. Accepte les adresses « Modicon » (40001 = holding 0, 30001 = input 0, 00001 = coil 0, 10001 = discrete 0).
fn parse_zone_addr(zone: Option<&str>, addr: &str) -> Result<(String, u16), String> {
    let a = addr.trim().trim_matches('"');
    let n: u32 = match a.strip_prefix("0x").or_else(|| a.strip_prefix("0X")) {
        Some(h) => u32::from_str_radix(h, 16).map_err(|_| format!("adresse invalide « {a} »"))?,
        None => a.parse().map_err(|_| format!("adresse invalide « {a} »"))?,
    };
    let z = zone.map(norm).unwrap_or_default();
    let from_zone = match z.as_str() {
        "holding" | "holdingregister" | "holdingregisters" | "hr" | "fc03" | "03" | "3" | "4x" | "lecturecriture" => Some("holding"),
        "input" | "inputregister" | "inputregisters" | "ir" | "fc04" | "04" | "4" | "3x" | "lecture" | "lectureseule" => Some("input"),
        "coil" | "coils" | "fc01" | "01" | "1" | "0x" => Some("coil"),
        "discrete" | "discreteinput" | "discreteinputs" | "di" | "fc02" | "02" | "2" | "1x" => Some("discrete"),
        "" => None,
        other => return Err(format!("zone inconnue « {other} »")),
    };
    if let Some(z) = from_zone {
        // Zone explicite : on convertit seulement une adresse Modicon à 5 chiffres de cette zone
        // (40001 -> 0). Pour les coils, l'adresse est toujours prise telle quelle.
        let base = match z {
            "holding" => Some(40001),
            "input" => Some(30001),
            "discrete" => Some(10001),
            _ => None,
        };
        let off = match (modicon_6digit(n), base) {
            (Some((mz, o)), _) if mz == z => o,
            (_, Some(b)) if (b..b + 9999).contains(&n) => n - b,
            _ => n,
        };
        return Ok((z.to_string(), u16::try_from(off).map_err(|_| format!("adresse {n} hors limites"))?));
    }
    // Sans zone : l'adresse seule doit être au format Modicon à 5 chiffres, sinon holding.
    if let Some((z, off)) = modicon_6digit(n) {
        return Ok((z.to_string(), u16::try_from(off).map_err(|_| format!("adresse {n} hors limites"))?));
    }
    let (z, off) = match n {
        40001..=49999 => ("holding", n - 40001),
        30001..=39999 => ("input", n - 30001),
        10001..=19999 => ("discrete", n - 10001),
        _ => ("holding", n),
    };
    Ok((z.to_string(), u16::try_from(off).map_err(|_| format!("adresse {n} hors limites"))?))
}

/// Déplace l'élément `from` pour qu'il prenne la place `to` (glisser-déposer d'une ligne).
pub fn move_row<T>(v: &mut Vec<T>, from: usize, to: usize) {
    if from >= v.len() || to >= v.len() || from == to {
        return;
    }
    let item = v.remove(from);
    v.insert(to, item);
}

/// Importe une table depuis un CSV (séparateur `;` `,` ou tabulation, avec ou sans en-tête).
/// Colonnes reconnues : nom/name/libellé, adresse/address, zone/table/fc, type/format, ordre/order,
/// échelle/scale, décalage/offset, groupe/group, nombre/count. (Les colonnes attendu/tolérance des anciennes versions sont ignorées.)
pub fn import_csv(text: &str) -> Result<Vec<Check>, String> {
    let text = text.trim_start_matches('\u{feff}');
    let first = text.lines().find(|l| !l.trim().is_empty()).ok_or("fichier vide")?;
    let sep = [';', '\t', ','].into_iter().max_by_key(|c| first.matches(*c).count()).unwrap();
    let split = |l: &str| -> Vec<String> { l.split(sep).map(|c| c.trim().trim_matches('"').trim().to_string()).collect() };
    let rows: Vec<Vec<String>> = text.lines().filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#')).map(split).collect();

    let names = |c: &str| -> Option<&'static str> {
        Some(match norm(c).as_str() {
            "nom" | "name" | "libelle" | "label" | "designation" | "description" | "signal" | "variable" => "name",
            "adresse" | "address" | "addr" | "registre" | "register" | "reg" => "address",
            "zone" | "table" | "fc" | "fonction" | "function" | "memoire" | "area" => "zone",
            "type" | "format" | "datatype" | "typededonnee" | "typededonnees" => "format",
            "ordre" | "order" | "endianness" | "byteorder" | "wordorder" => "order",
            "echelle" | "scale" | "facteur" | "factor" | "coefficient" | "gain" => "scale",
            "decalage" | "offset" => "offset",
            "groupe" | "group" => "group",
            "unite" | "unit" => "unit",
            "nombre" | "count" | "longueur" | "length" | "taille" | "size" => "count",
            _ => return None,
        })
    };
    let header: Vec<Option<&'static str>> = rows[0].iter().map(|c| names(c)).collect();
    let has_header = header.iter().filter(|h| h.is_some()).count() >= 2 && header.contains(&Some("address"));
    let (cols, data): (Vec<Option<&'static str>>, &[Vec<String>]) = if has_header {
        (header, &rows[1..])
    } else {
        // Sans en-tête : nom ; adresse ; type  (ou adresse ; type)
        let n = rows[0].len();
        (if n >= 3 { vec![Some("name"), Some("address"), Some("format")] } else if n == 2 { vec![Some("address"), Some("format")] } else { vec![Some("address")] }, &rows[..])
    };

    let mut out = Vec::new();
    for (i, r) in data.iter().enumerate() {
        let line = i + 1 + has_header as usize;
        let get = |k: &str| cols.iter().position(|c| *c == Some(k)).and_then(|p| r.get(p)).map(|s| s.as_str()).filter(|s| !s.is_empty());
        let addr = get("address").ok_or_else(|| format!("ligne {line} : adresse manquante"))?;
        let (zone, address) = parse_zone_addr(get("zone"), addr).map_err(|e| format!("ligne {line} : {e}"))?;
        let format = match get("format") {
            Some(f) => parse_format(f).ok_or_else(|| format!("ligne {line} : type inconnu « {f} »"))?,
            None => DataFormat::U16,
        };
        let num = |k: &str, d: f64| -> Result<f64, String> {
            match get(k) {
                Some(v) => v.replace(',', ".").parse().map_err(|_| format!("ligne {line} : « {v} » n'est pas un nombre ({k})")),
                None => Ok(d),
            }
        };
        out.push(Check {
            name: get("name").map(str::to_string).unwrap_or_else(|| format!("{} {}", zone, address)),
            zone,
            address,
            format,
            order: match get("order") {
                Some(o) => parse_order(o).ok_or_else(|| format!("ligne {line} : ordre inconnu « {o} »"))?,
                None => ByteOrder::Abcd,
            },
            count: get("count").and_then(|c| c.parse().ok()),
            scale: num("scale", 1.0)?,
            offset: num("offset", 0.0)?,
            group: get("group").unwrap_or("").to_string(),
            addr_style: Default::default(),
            unit: get("unit").unwrap_or("").to_string(),
        });
    }
    if out.is_empty() {
        return Err("aucune ligne exploitable".into());
    }
    Ok(out)
}

/// Export CSV d'une table (point-virgule, lisible dans Excel en français).
pub fn export_csv(rows: &[Check]) -> String {
    let mut s = String::from("nom;zone;adresse;type;ordre;echelle;decalage;groupe;unite;nombre\n");
    for c in rows {
        let ty = serde_json::to_value(c.format).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default();
        let or = serde_json::to_value(c.order).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default();
        // `nombre` : nombre de registres (indispensable pour ascii/hex, vide sinon).
        let count = c.count.map(|n| n.to_string()).unwrap_or_default();
        s.push_str(&format!("{};{};{};{};{};{};{};{};{};{count}\n", c.name.replace(';', ","), c.zone, c.address, ty, or, c.scale, c.offset, c.group.replace(';', ","), c.unit.replace(';', ",")));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_with_header_and_modicon() {
        let t = "Nom;Adresse;Type;Attendu;Echelle\nTension L1;40001;float32;230,5;1\nCompteur;40010;uint32;;0.1\nEtat;10001;;1;\n";
        // la colonne « Attendu » (ancien format) est ignorée
        let r = import_csv(t).unwrap();
        assert_eq!(r.len(), 3);
        assert_eq!((r[0].zone.as_str(), r[0].address, r[0].format), ("holding", 0, DataFormat::F32));
        assert_eq!((r[1].address, r[1].format, r[1].scale), (9, DataFormat::U32, 0.1));
        assert_eq!((r[2].zone.as_str(), r[2].address), ("discrete", 0));
    }

    #[test]
    fn csv_zone_column_and_no_header() {
        let r = import_csv("name,zone,address,type\nTemp,input,100,int16\nMode,fc03,7,word\n").unwrap();
        assert_eq!((r[0].zone.as_str(), r[0].address, r[0].format), ("input", 100, DataFormat::I16));
        assert_eq!((r[1].zone.as_str(), r[1].address), ("holding", 7));
        let r = import_csv("Débit;0x10;float\nPression;20;real").unwrap();
        assert_eq!((r[0].address, r[0].format, r[1].address), (16, DataFormat::F32, 20));
        assert!(import_csv("\n\n").is_err());
        assert!(import_csv("Nom;Adresse\nX;abc\n").unwrap_err().contains("ligne 2"));
        assert!(import_csv("Nom;Adresse;Type\nX;1;bidule\n").unwrap_err().contains("type inconnu"));
    }

    #[test]
    fn modicon_six_digits() {
        assert_eq!(modicon_6digit(400001), Some(("holding", 0)));
        assert_eq!(modicon_6digit(300010), Some(("input", 9)));
        assert_eq!(modicon_6digit(100001), Some(("discrete", 0)));
        assert_eq!(modicon_6digit(40001), None);
        let r = import_csv("Nom;Adresse;Type\nAI;400001;float32\nT;300005;int16\n").unwrap();
        assert_eq!((r[0].zone.as_str(), r[0].address), ("holding", 0));
        assert_eq!((r[1].zone.as_str(), r[1].address), ("input", 4));
        let r = import_csv("Nom;Zone;Adresse\nX;holding;400002\n").unwrap();
        assert_eq!((r[0].zone.as_str(), r[0].address), ("holding", 1));
    }

    #[test]
    fn old_project_file_still_loads() {
        // ancien format : lignes avec « expected »/« tolerance », sans groupes ni version
        let old = r#"{"devices":[{"id":1,"name":"A","conn":{"link":"tcp","host":"1.2.3.4","port":502,"serial":"","baud":9600,"parity":"none","unit":1,"timeout_ms":1000},"table":[{"name":"x","address":3,"format":"f32","expected":"1.5","tolerance":0.1}]}],"next_id":2}"#;
        let p: Project = serde_json::from_str(old).unwrap();
        assert_eq!(p.version, 0);
        assert_eq!(p.devices[0].table[0].group, "");
        assert!(p.devices[0].groups.is_empty());
    }

    #[test]
    fn move_rows() {
        let mut v = vec!['a', 'b', 'c', 'd'];
        move_row(&mut v, 0, 2);
        assert_eq!(v, ['b', 'c', 'a', 'd']);
        move_row(&mut v, 3, 0);
        assert_eq!(v, ['d', 'b', 'c', 'a']);
        move_row(&mut v, 1, 9);
        move_row(&mut v, 2, 2);
        assert_eq!(v, ['d', 'b', 'c', 'a'], "indices hors limites ou identiques : rien ne bouge");
    }

    #[test]
    fn csv_unit_column() {
        let r = import_csv("Nom;Adresse;Type;Unité\nTension;0;float32;V\n").unwrap();
        assert_eq!(r[0].unit, "V");
        assert_eq!(import_csv(&export_csv(&r)).unwrap()[0].unit, "V");
    }

    #[test]
    fn csv_roundtrip() {
        let rows = import_csv("Nom;Adresse;Type;Ordre;Groupe\nV;5;float32;cdab;Mesures\n").unwrap();
        let back = import_csv(&export_csv(&rows)).unwrap();
        assert_eq!((back[0].address, back[0].format, back[0].order, back[0].group.as_str()), (5, DataFormat::F32, ByteOrder::Cdab, "Mesures"));
    }

    #[test]
    fn csv_roundtrip_keeps_count() {
        // ascii/hex : sans `count`, la ligne réimportée ne peut plus être lue
        let rows = import_csv("Nom;Adresse;Type;Nombre\nN° de série;10;ascii;8\nBrut;20;hex;3\nT;30;uint16;\n").unwrap();
        let back = import_csv(&export_csv(&rows)).unwrap();
        assert_eq!(back.iter().map(|c| c.count).collect::<Vec<_>>(), vec![Some(8), Some(3), None]);
        assert_eq!(back[0].register_count(), Ok(8));
    }

    #[test]
    fn config_checks() {
        let level = |c: &Conn, label: &str, ports: &[String]| c.check(ports).into_iter().find(|x| x.label.starts_with(label)).map(|x| x.level);
        let mut c = Conn { host: "192.168.1.300".into(), ..Conn::default() };
        assert_eq!(level(&c, "Adresse IP", &[]), Some(Level::Bad));
        c.host = "192.168.1.20".into();
        assert_eq!(level(&c, "Adresse IP", &[]), Some(Level::Ok));
        c.host = "compteur.local".into();
        assert_eq!(level(&c, "Hôte", &[]), Some(Level::Ok));
        c.port = 4001;
        assert_eq!(level(&c, "Port", &[]), Some(Level::Info));
        c.unit = 0;
        assert_eq!(level(&c, "Adresse esclave", &[]), Some(Level::Info));
        let s = Conn { link: Link::Serial, serial: "COM3".into(), baud: 9600, parity: ParityArg::Even, unit: 0, timeout_ms: 100, ..Conn::default() };
        let ports = ["COM3".to_string()];
        assert_eq!(level(&s, "Port série", &ports), Some(Level::Ok));
        assert_eq!(level(&s, "Port série", &[]), Some(Level::Bad), "port absent");
        assert_eq!(level(&s, "Adresse esclave", &ports), Some(Level::Bad), "0 en série");
        assert_eq!(level(&s, "Délai", &ports), Some(Level::Warn), "100 ms trop court à 9600 bauds");
        assert_eq!(level(&Conn { timeout_ms: 400, unit: 5, ..s.clone() }, "Délai", &ports), Some(Level::Ok));
        assert_eq!(level(&Conn { baud: 12345, ..s.clone() }, "Vitesse", &ports), Some(Level::Warn));
    }

    #[test]
    fn project_dedup_and_save() {
        let mut p = Project::default();
        let f = Found { transport: "tcp".into(), target: "10.0.0.5:502".into(), unit: 2, response: String::new(), device_id: None };
        assert!(p.add_found(&f).is_some());
        assert!(p.add_found(&f).is_none(), "doublon");
        let dir = std::env::temp_dir().join(format!("ms-test-{}", std::process::id()));
        let path = dir.join("p.json");
        p.save(&path).unwrap();
        let q = Project::load(&path).unwrap();
        assert_eq!(q.devices.len(), 1);
        assert_eq!(q.devices[0].conn.host, "10.0.0.5");
        assert!(q.devices[0].from_scan);
        let _ = std::fs::remove_dir_all(dir);
    }
}
