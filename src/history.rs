//! Values read during the live view, kept in memory to draw curves.
//!
//! A series is identified by what is read and how it is converted, not by its row number: it
//! follows the row when the table is reordered and starts again when the row is changed.

use crate::decode::{decode, DataFormat};
use crate::verify::{Check, CheckResult};
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{SystemTime, UNIX_EPOCH};

/// Points kept per series.
pub const CAPACITY: usize = 300;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Key {
    zone: String,
    address: u16,
    format: &'static str,
    order: &'static str,
    scale: u64,
    offset: u64,
    bit: Option<u8>,
}

impl Key {
    pub fn of(c: &Check) -> Key {
        // bit zones ignore the format, order and scaling of the row
        let bit = c.is_bit_zone();
        Key {
            zone: c.zone.clone(),
            address: c.address,
            format: if bit { "bit" } else { c.format.label() },
            order: if bit { "" } else { c.order.label() },
            scale: if bit { 0 } else { c.scale.to_bits() },
            offset: if bit { 0 } else { c.offset.to_bits() },
            bit: c.single_bit(),
        }
    }
}

/// Can the row be drawn as a curve? (not text, raw hex or a word shown as all its bits)
pub fn plottable(c: &Check) -> bool {
    c.is_bit_zone() || c.single_bit().is_some() || (!c.bits && !matches!(c.format, DataFormat::Ascii | DataFormat::Hex))
}

/// Number to plot for a read, `None` if it failed or is not a finite number.
pub fn value(c: &Check, r: &CheckResult) -> Option<f64> {
    if !r.ok || !plottable(c) {
        return None;
    }
    if c.is_bit_zone() {
        return r.raw.first().map(|&b| b as f64);
    }
    if let Some(n) = c.single_bit() {
        return crate::conv::logical_from_regs(&r.raw, c.format, c.order).map(|l| ((l >> n) & 1) as f64);
    }
    let x = decode(&r.raw, c.format, c.order).ok()?.as_f64()?;
    // the same rounding as the value shown in the table
    crate::conv::scaled_num(x, c.scale, c.offset).parse::<f64>().ok().filter(|y| y.is_finite())
}

/// One read cycle: the value of each plottable row.
pub fn samples(rows: &[Check], results: &[CheckResult]) -> Vec<(Key, Option<f64>)> {
    rows.iter().zip(results).filter(|(c, _)| plottable(c)).map(|(c, r)| (Key::of(c), value(c, r))).collect()
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    /// Seconds since 1970 (UTC).
    pub t: f64,
    /// `None`: no value (failed read or interruption), the curve is cut.
    pub v: Option<f64>,
}

pub fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

#[derive(Debug, Default)]
pub struct History {
    series: HashMap<Key, VecDeque<Point>>,
}

fn add(q: &mut VecDeque<Point>, p: Point) {
    // one cut is enough, and a series never starts with one
    if p.v.is_none() && q.back().is_none_or(|b| b.v.is_none()) {
        return;
    }
    if q.len() >= CAPACITY {
        q.pop_front();
    }
    q.push_back(p);
}

impl History {
    /// Records a cycle and forgets the series of rows that were removed or changed.
    pub fn record(&mut self, t: f64, cycle: &[(Key, Option<f64>)]) {
        let mut seen = HashSet::new();
        for (k, v) in cycle {
            // two rows reading the same value share one series
            if seen.insert(k) {
                add(self.series.entry(k.clone()).or_default(), Point { t, v: *v });
            }
        }
        self.series.retain(|k, _| seen.contains(k));
    }

    /// Cuts every curve (connection lost, reading stopped and started again).
    pub fn cut(&mut self, t: f64) {
        for q in self.series.values_mut() {
            add(q, Point { t, v: None });
        }
    }

    pub fn clear(&mut self) {
        self.series.clear();
    }

    pub fn get(&self, k: &Key) -> Option<&VecDeque<Point>> {
        self.series.get(k).filter(|q| !q.is_empty())
    }
}

/// Continuous pieces of a series, as (time, value).
pub fn segments(q: &VecDeque<Point>) -> Vec<Vec<(f64, f64)>> {
    let mut out: Vec<Vec<(f64, f64)>> = vec![vec![]];
    for p in q {
        match p.v {
            Some(v) => out.last_mut().unwrap().push((p.t, v)),
            None => out.push(vec![]),
        }
    }
    out.retain(|s| !s.is_empty());
    out
}

/// CSV of a series: seconds since the first point, Unix time, value (empty where the curve is cut).
pub fn to_csv(q: &VecDeque<Point>) -> String {
    let start = q.front().map(|p| p.t).unwrap_or(0.0);
    let mut s = String::from(crate::prefs::tr("secondes;temps_unix;valeur\n", "seconds;unix_time;value\n"));
    for p in q {
        let v = p.v.map(crate::conv::fmt_num).unwrap_or_default();
        s.push_str(&format!("{:.3};{:.3};{v}\n", p.t - start, p.t));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(json: &str) -> Check {
        serde_json::from_str(json).unwrap()
    }

    fn read(raw: &[u16]) -> CheckResult {
        CheckResult { name: String::new(), address: 0, raw: raw.to_vec(), value: None, ok: true, detail: String::new() }
    }

    #[test]
    fn values() {
        let c = check(r#"{"name":"t","address":0,"format":"i16","scale":0.1,"offset":1}"#);
        assert_eq!(value(&c, &read(&[0xFF9C])), Some(-9.0));
        assert_eq!(value(&c, &CheckResult { ok: false, ..read(&[1]) }), None);
        let f = check(r#"{"name":"t","address":0,"format":"f32"}"#);
        assert_eq!(value(&f, &read(&[0x7FC0, 0])), None, "NaN is not drawn");
        let coil = check(r#"{"name":"t","zone":"coil","address":0,"format":"f64","scale":5}"#);
        assert_eq!(value(&coil, &read(&[1])), Some(1.0), "a coil is 0 or 1, whatever the row says");
        for text in [r#""format":"ascii","count":1"#, r#""format":"hex","count":1"#, r#""format":"u16","bits":true"#] {
            assert!(!plottable(&check(&format!(r#"{{"name":"t","address":0,{text}}}"#))), "{text}");
        }
    }

    #[test]
    fn series_follow_the_row() {
        let a = check(r#"{"name":"a","address":0,"format":"u16"}"#);
        let b = check(r#"{"name":"b","address":1,"format":"u16"}"#);
        let mut h = History::default();
        h.record(1.0, &samples(&[a.clone(), b.clone()], &[read(&[10]), read(&[20])]));
        // rows swapped, one renamed
        let renamed = Check { name: "other".into(), ..b.clone() };
        h.record(2.0, &samples(&[renamed, a.clone()], &[read(&[21]), read(&[11])]));
        assert_eq!(segments(h.get(&Key::of(&a)).unwrap()), vec![vec![(1.0, 10.0), (2.0, 11.0)]]);
        assert_eq!(segments(h.get(&Key::of(&b)).unwrap()), vec![vec![(1.0, 20.0), (2.0, 21.0)]]);
        // scale changed: the old curve is dropped
        let scaled = Check { scale: 0.1, ..a.clone() };
        h.record(3.0, &samples(std::slice::from_ref(&scaled), &[read(&[30])]));
        assert!(h.get(&Key::of(&a)).is_none() && h.get(&Key::of(&b)).is_none());
        assert_eq!(h.get(&Key::of(&scaled)).unwrap().len(), 1);
    }

    #[test]
    fn cuts_capacity_and_csv() {
        let k = Key::of(&check(r#"{"name":"a","address":0,"format":"u16"}"#));
        let mut h = History::default();
        h.record(0.0, &[(k.clone(), None)]);
        assert!(h.get(&k).is_none(), "a series does not start with a cut");
        h.record(1.0, &[(k.clone(), Some(1.0))]);
        h.cut(2.0);
        h.record(3.0, &[(k.clone(), None)]);
        h.record(4.0, &[(k.clone(), Some(2.0)), (k.clone(), Some(2.0))]);
        let q = h.get(&k).unwrap();
        assert_eq!(segments(q), vec![vec![(1.0, 1.0)], vec![(4.0, 2.0)]]);
        assert_eq!(to_csv(q).lines().skip(1).collect::<Vec<_>>(), ["0.000;1.000;1", "1.000;2.000;", "3.000;4.000;2"]);
        for i in 0..CAPACITY + 10 {
            h.record(10.0 + i as f64, &[(k.clone(), Some(i as f64))]);
        }
        assert_eq!(h.get(&k).unwrap().len(), CAPACITY);
    }
}
