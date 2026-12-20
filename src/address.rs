//! Address input and display: Auto / Decimal / Hexadecimal / Modicon.
//!
//! Project files only store the **zone** and the **wire address** (first register = 0).
//! The base (0 or 1) and the notation only affect input and display.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum AddrMode {
    /// Guess: `0x…` = hexadecimal, 5 or 6 Modicon digits (40001, 400001…) = Modicon, otherwise decimal.
    #[default]
    Auto,
    Decimal,
    Hex,
    /// 5 digits: 40001, 30001, 10001, 00001
    Modicon,
    /// 6 digits: 400001, 300001, 100001
    Modicon6,
}

impl AddrMode {
    /// How an entry was typed ("Auto" remembers it for each row).
    pub fn detect(input: &str) -> AddrMode {
        let t = input.trim().replace(['_', ' '], "");
        if t.starts_with("0x") || t.starts_with("0X") {
            return AddrMode::Hex;
        }
        let digits = t.chars().all(|c| c.is_ascii_digit());
        match (digits, t.len(), t.parse::<u32>().ok().and_then(from_modicon)) {
            (true, 6, Some(_)) => AddrMode::Modicon6,
            (true, 5, Some(_)) => AddrMode::Modicon,
            _ => AddrMode::Decimal,
        }
    }
}

pub const ZONES: [&str; 4] = ["coil", "discrete", "input", "holding"];

/// 5-digit Modicon prefix of each zone (0xxxx, 1xxxx, 3xxxx, 4xxxx).
fn modicon_base(zone: &str) -> Option<u32> {
    Some(match zone {
        "coil" => 1,
        "discrete" => 10001,
        "input" => 30001,
        "holding" => 40001,
        _ => return None,
    })
}

/// Zone and wire address of a Modicon number (5 or 6 digits), `None` if it is not one.
pub fn from_modicon(n: u32) -> Option<(&'static str, u32)> {
    match n {
        400001..=465536 => Some(("holding", n - 400001)),
        300001..=365536 => Some(("input", n - 300001)),
        100001..=165536 => Some(("discrete", n - 100001)),
        1..=9999 => Some(("coil", n - 1)),
        10001..=19999 => Some(("discrete", n - 10001)),
        30001..=39999 => Some(("input", n - 30001)),
        40001..=49999 => Some(("holding", n - 40001)),
        _ => None,
    }
}

/// Parses a typed address. `zone` is the default zone, used when the notation gives none.
/// `base`: 0 or 1 (with base 1, "1" is the first register; applies to decimal and hex).
/// Returns (zone, wire address).
pub fn parse_address(input: &str, mode: AddrMode, zone: &str, base: u8) -> Result<(String, u16), String> {
    let t = input.trim().replace(['_', ' '], "");
    if t.is_empty() {
        return Err(crate::prefs::tr("adresse vide", "empty address").into());
    }
    let is_hex = |s: &str| s.starts_with("0x") || s.starts_with("0X");
    let hex = |s: &str| u32::from_str_radix(&s[2..], 16).map_err(|_| format!("{} {}", crate::prefs::tr("hexadécimal invalide", "invalid hexadecimal"), crate::prefs::quoted(input)));
    let dec = |s: &str| s.parse::<u32>().map_err(|_| format!("{} {}", crate::prefs::tr("nombre invalide", "invalid number"), crate::prefs::quoted(input)));
    let mode = match mode {
        AddrMode::Auto if is_hex(&t) => AddrMode::Hex,
        // in Auto, 5 or 6 digits that form a Modicon number are read as Modicon ("40001")
        AddrMode::Auto if t.len() >= 5 && t.chars().all(|c| c.is_ascii_digit()) && from_modicon(dec(&t)?).is_some() => AddrMode::Modicon,
        AddrMode::Auto => AddrMode::Decimal,
        m => m,
    };
    let finish = |z: &str, n: u32| -> Result<(String, u16), String> {
        let wire = n.checked_sub(base as u32).ok_or_else(|| format!("{} {n} {} {base}", crate::prefs::tr("adresse", "address"), crate::prefs::tr("impossible en base", "impossible with base")))?;
        u16::try_from(wire).map(|a| (z.to_string(), a)).map_err(|_| format!("{} {wire} {} (0–65535)", crate::prefs::tr("adresse", "address"), crate::prefs::tr("hors limites", "out of range")))
    };
    match mode {
        AddrMode::Decimal => finish(zone, dec(&t)?),
        AddrMode::Hex => finish(zone, if is_hex(&t) { hex(&t)? } else { u32::from_str_radix(&t, 16).map_err(|_| format!("{} {}", crate::prefs::tr("hexadécimal invalide", "invalid hexadecimal"), crate::prefs::quoted(input)))? }),
        AddrMode::Modicon | AddrMode::Modicon6 => {
            // Modicon: the first register is always number 1 of the zone, whatever the base.
            let (z, off) = from_modicon(dec(&t)?).ok_or_else(|| format!("{} {} (0xxxx, 1xxxx, 3xxxx, 4xxxx)", crate::prefs::quoted(input), crate::prefs::tr("n'est pas une adresse Modicon", "is not a Modicon address")))?;
            u16::try_from(off).map(|a| (z.to_string(), a)).map_err(|_| crate::prefs::tr("adresse hors limites", "address out of range").to_string())
        }
        AddrMode::Auto => unreachable!(),
    }
}

/// Formats a wire address in the given notation (Auto = decimal).
pub fn format_address(zone: &str, wire: u16, mode: AddrMode, base: u8) -> String {
    match mode {
        AddrMode::Auto | AddrMode::Decimal => (wire as u32 + base as u32).to_string(),
        AddrMode::Hex => format!("0x{:04X}", wire as u32 + base as u32),
        AddrMode::Modicon6 => match zone {
            "coil" => format!("{:06}", wire as u32 + 1),
            "discrete" => (100001 + wire as u32).to_string(),
            "input" => (300001 + wire as u32).to_string(),
            "holding" => (400001 + wire as u32).to_string(),
            _ => (wire as u32 + base as u32).to_string(),
        },
        AddrMode::Modicon => match modicon_base(zone) {
            Some(b) if wire < 9999 => format!("{:05}", b + wire as u32),
            // 6 digits: 1xxxxx, 3xxxxx, 4xxxxx (coils have no unambiguous 6-digit form: decimal)
            Some(b) if zone != "coil" => format!("{}", (b - 1) / 10000 * 100000 + 1 + wire as u32),
            _ => (wire as u32 + base as u32).to_string(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use AddrMode::*;

    #[test]
    fn parse_modes() {
        assert_eq!(parse_address("40001", Auto, "holding", 0).unwrap(), ("holding".into(), 0));
        assert_eq!(parse_address("30010", Auto, "holding", 0).unwrap(), ("input".into(), 9));
        assert_eq!(parse_address("400001", Auto, "holding", 0).unwrap(), ("holding".into(), 0));
        assert_eq!(parse_address("0x10", Auto, "holding", 0).unwrap(), ("holding".into(), 16));
        assert_eq!(parse_address("100", Auto, "input", 0).unwrap(), ("input".into(), 100));
        assert_eq!(parse_address("100", Decimal, "input", 1).unwrap(), ("input".into(), 99));
        assert_eq!(parse_address("FF", Hex, "holding", 0).unwrap(), ("holding".into(), 255));
        assert_eq!(parse_address("10001", Modicon, "holding", 1).unwrap(), ("discrete".into(), 0));
        assert_eq!(parse_address("00001", Modicon, "holding", 0).unwrap(), ("coil".into(), 0));
        assert!(parse_address("0", Decimal, "holding", 1).is_err(), "base 1: 0 does not exist");
        assert!(parse_address("70000", Decimal, "holding", 0).is_err());
        assert!(parse_address("zz", Auto, "holding", 0).is_err());
        assert!(parse_address("20000", Modicon, "holding", 0).is_err());
    }

    #[test]
    fn format_modes() {
        assert_eq!(format_address("holding", 0, Modicon, 0), "40001");
        assert_eq!(format_address("input", 9, Modicon, 0), "30010");
        assert_eq!(format_address("coil", 0, Modicon, 0), "00001");
        assert_eq!(format_address("holding", 16, Hex, 0), "0x0010");
        assert_eq!(format_address("holding", 16, Decimal, 1), "17");
        assert_eq!(format_address("holding", 10000, Modicon, 0), "410001");
    }

    #[test]
    fn detect_and_six_digits() {
        assert_eq!(AddrMode::detect("400001"), Modicon6);
        assert_eq!(AddrMode::detect("40001"), Modicon);
        assert_eq!(AddrMode::detect("0x10"), Hex);
        assert_eq!(AddrMode::detect("12"), Decimal);
        assert_eq!(AddrMode::detect("40000"), Decimal);
        assert_eq!(format_address("holding", 0, Modicon6, 0), "400001");
        assert_eq!(format_address("holding", 1, Modicon6, 0), "400002");
        assert_eq!(format_address("input", 9, Modicon6, 0), "300010");
        assert_eq!(format_address("coil", 0, Modicon6, 0), "000001");
        assert_eq!(parse_address("400002", Auto, "holding", 0).unwrap(), ("holding".into(), 1));
        assert_eq!(parse_address("000001", Modicon6, "holding", 0).unwrap(), ("coil".into(), 0));
    }

    #[test]
    fn roundtrip() {
        for zone in ZONES {
            for wire in [0u16, 1, 9, 255, 9998, 12000, 40000] {
                for mode in [Decimal, Hex, Modicon, Modicon6] {
                    if matches!(mode, Modicon | Modicon6) && zone == "coil" && wire >= 9998 { continue; }
                    for base in [0u8, 1] {
                        let s = format_address(zone, wire, mode, base);
                        let (z, a) = parse_address(&s, mode, zone, base).unwrap();
                        assert_eq!((z.as_str(), a), (zone, wire), "{zone} {wire} {mode:?} base {base} -> {s}");
                    }
                }
            }
        }
    }
}
