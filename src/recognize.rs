//! Clues about what a scan found: which official profile it looks like, and which pairs of
//! registers could be a 32-bit float. Modbus never says the type of a register, so these are
//! suggestions: nothing is applied without the user asking.

use crate::decode::{decode, ByteOrder, DataFormat};
use crate::profile::Profile;
use std::collections::HashMap;

/// Addresses that answered: (zone, wire address) → value.
pub type Found = HashMap<(String, u16), u16>;

/// Rows of a profile needed before saying a device looks like it.
const MIN_ROWS: usize = 5;
/// Share of the profile rows that must answer.
const MIN_SHARE: f64 = 0.8;

#[derive(Debug, Clone, PartialEq)]
pub struct Match {
    pub profile: Profile,
    /// Rows whose registers all answered / rows inside the scanned range.
    pub answering: usize,
    pub tested: usize,
    /// The device identification (function 43) names the model of the profile.
    pub identified: bool,
}

/// A float read with a wrong address or order is usually huge, tiny or not a number.
fn plausible(x: f64) -> bool {
    x == 0.0 || (x.is_finite() && (0.001..=10_000_000.0).contains(&x.abs()))
}

fn float(regs: [u16; 2], order: ByteOrder) -> Option<f64> {
    decode(&regs, DataFormat::F32, order).ok()?.as_f64()
}

/// Profiles that fit what answered, best first. `range`: scanned wire addresses (rows outside
/// it are not counted); `zones`: scanned zones; `identity`: the device identification texts.
pub fn matches(profiles: &[Profile], found: &Found, range: (u16, u16), zones: &[&str], identity: &[String]) -> Vec<Match> {
    let identity = identity.join(" ").to_lowercase();
    let mut out: Vec<Match> = profiles
        .iter()
        .filter_map(|p| {
            let (mut tested, mut answering, mut floats, mut bad_floats) = (0, 0, 0, 0);
            for r in &p.rows {
                let n = r.register_count().ok()?;
                let end = r.address.checked_add(n - 1)?;
                if !zones.contains(&r.zone.as_str()) || r.address < range.0 || end > range.1 {
                    continue;
                }
                tested += 1;
                let regs: Option<Vec<u16>> = (r.address..=end).map(|a| found.get(&(r.zone.clone(), a)).copied()).collect();
                let Some(regs) = regs else { continue };
                answering += 1;
                if r.format == DataFormat::F32 && !r.is_bit_zone() {
                    floats += 1;
                    if float([regs[0], regs[1]], r.order).is_none_or(|x| !plausible(x)) {
                        bad_floats += 1;
                    }
                }
            }
            let model = p.model.trim().to_lowercase();
            let identified = model.len() >= 3 && identity.contains(&model);
            // a device that answers everywhere fits every profile: the values must make sense too
            let fits = tested >= MIN_ROWS && answering as f64 >= tested as f64 * MIN_SHARE && bad_floats * 4 <= floats;
            (fits || identified).then(|| Match { profile: p.clone(), answering, tested, identified })
        })
        .collect();
    out.sort_by(|a, b| {
        let share = |m: &Match| m.answering as f64 / m.tested.max(1) as f64;
        (b.identified, share(b), b.answering).partial_cmp(&(a.identified, share(a), a.answering)).unwrap_or(std::cmp::Ordering::Equal)
    });
    out
}

/// Two registers that read like a float.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FloatPair {
    pub order: ByteOrder,
    pub value: f64,
}

/// Decimals needed to write the float exactly: a setpoint or a measurement usually has few
/// (230.5), a pair read across two neighbouring values has many (230.00595).
fn decimals(x: f64) -> u32 {
    (0..7).find(|d| {
        let p = 10f64.powi(*d as i32);
        ((x * p).round() / p) as f32 == x as f32
    }).unwrap_or(7)
}

/// Non-overlapping float pairs in a run of neighbouring registers: (index of the first one, pair).
/// Where two candidates share a register, the rounder value wins.
pub fn float_pairs(values: &[u16]) -> Vec<(usize, FloatPair)> {
    let candidate = |i: usize| values.get(i + 1).and_then(|b| float_pair(values[i], *b));
    let mut out = Vec::new();
    let mut i = 0;
    while i + 1 < values.len() {
        match candidate(i) {
            Some(p) if candidate(i + 1).is_none_or(|next| decimals(next.value) >= decimals(p.value)) => {
                out.push((i, p));
                i += 2;
            }
            _ => i += 1,
        }
    }
    out
}

/// A float suggestion needs a believable magnitude and a non-zero exponent word: two small
/// integers, or an integer followed by zero, must not be proposed.
pub fn float_pair(first: u16, second: u16) -> Option<FloatPair> {
    [ByteOrder::Abcd, ByteOrder::Cdab].into_iter().find_map(|order| {
        let (high, low) = if order == ByteOrder::Abcd { (first, second) } else { (second, first) };
        let value = float([first, second], order)?;
        // below 0x3A00 / above 0x4B00 (positive) the magnitude is not one of a measurement
        let exponent = high & 0x7FFF;
        let believable = (0x3A00..0x4B00).contains(&exponent) && (0.01..=1_000_000.0).contains(&value.abs());
        // small integers in the low word next to a mid-range integer look like floats: a real
        // measurement almost never has such a low word, unless it is a round number (0)
        (believable && (low == 0 || low > 0x00FF)).then_some(FloatPair { order, value })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decode::encode;
    use crate::verify::Check;

    fn row(address: u16, format: &str) -> Check {
        serde_json::from_str(&format!(r#"{{"name":"r{address}","address":{address},"format":"{format}"}}"#)).unwrap()
    }

    fn found(values: &[(u16, u16)]) -> Found {
        values.iter().map(|&(a, v)| (("holding".to_string(), a), v)).collect()
    }

    #[test]
    fn finds_the_profile_that_fits() {
        let mut fits = Profile::new("fits", (0..6).map(|a| row(a, "u16")).collect(), vec![]);
        fits.model = "PM-100".into();
        let other = Profile::new("other", (100..106).map(|a| row(a, "u16")).collect(), vec![]);
        let few = Profile::new("few", (0..3).map(|a| row(a, "u16")).collect(), vec![]);
        let all: Vec<(u16, u16)> = (0..6).map(|a| (a, 1)).collect();
        let m = matches(&[other.clone(), fits.clone(), few], &found(&all), (0, 299), &["holding"], &[]);
        assert_eq!(m.len(), 1);
        assert_eq!((m[0].profile.name.as_str(), m[0].answering, m[0].tested, m[0].identified), ("fits", 6, 6, false));
        // the identification alone is enough, and comes first
        let m = matches(&[other], &found(&all), (0, 299), &["holding"], &["Acme pm-100".into()]);
        assert!(m.is_empty(), "other profile has no model");
        let m = matches(&[fits.clone()], &found(&[]), (0, 299), &["holding"], &["Acme pm-100 v2".into()]);
        assert!(m[0].identified);
        // rows outside the scanned range or zones are not counted
        assert!(matches(&[fits.clone()], &found(&all), (100, 299), &["holding"], &[]).is_empty());
        assert!(matches(&[fits], &found(&all), (0, 299), &["input"], &[]).is_empty());
    }

    #[test]
    fn a_device_answering_everywhere_does_not_fit_float_profiles() {
        let p = Profile::new("floats", (0..6).map(|i| row(i * 2, "f32")).collect(), vec![]);
        let noise: Vec<(u16, u16)> = (0..12).map(|a| (a, 0xFFFF)).collect();
        assert!(matches(std::slice::from_ref(&p), &found(&noise), (0, 299), &["holding"], &[]).is_empty());
        let regs = encode(230.5, DataFormat::F32, ByteOrder::Abcd).unwrap();
        let good: Vec<(u16, u16)> = (0..12).map(|a| (a, regs[a as usize % 2])).collect();
        assert_eq!(matches(&[p], &found(&good), (0, 299), &["holding"], &[]).len(), 1);
    }

    #[test]
    fn a_neighbour_does_not_steal_the_real_pair() {
        // 390, then 230.5 and 49.98 as ABCD floats: (390, 0x4366) also looks like a float
        let mut regs = vec![390u16];
        regs.extend(encode(230.5, DataFormat::F32, ByteOrder::Abcd).unwrap());
        regs.extend(encode(49.98, DataFormat::F32, ByteOrder::Abcd).unwrap());
        assert!(float_pair(regs[0], regs[1]).is_some(), "the trap is there");
        let found: Vec<(usize, ByteOrder)> = float_pairs(&regs).iter().map(|(i, p)| (*i, p.order)).collect();
        assert_eq!(found, vec![(1, ByteOrder::Abcd), (3, ByteOrder::Abcd)]);
    }

    #[test]
    fn float_suggestions() {
        for v in [230.5, -12.25, 0.5, 49.98, 1234.5] {
            for order in [ByteOrder::Abcd, ByteOrder::Cdab] {
                let r = encode(v, DataFormat::F32, order).unwrap();
                let s = float_pair(r[0], r[1]).unwrap_or_else(|| panic!("{v} {order:?}"));
                assert_eq!(s.order, order, "{v}");
                assert!((s.value - v).abs() < 0.001);
            }
        }
        for (a, b) in [(0, 0), (1, 2), (215, 0), (500, 650), (65535, 65535), (1500, 3)] {
            assert_eq!(float_pair(a, b), None, "{a} {b}");
        }
    }
}
