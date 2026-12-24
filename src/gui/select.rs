//! Selection of table rows: gestures, criteria, deletion and undo. No drawing here.

use regbee::project::Device;
use regbee::verify::{Check, CheckResult};
use std::collections::BTreeSet;

/// Above this number of rows, a deletion is confirmed first.
pub const CONFIRM_ABOVE: usize = 10;
/// Deletions that can be undone.
const UNDO_MAX: usize = 20;

#[derive(Default)]
pub struct Selection {
    pub rows: BTreeSet<usize>,
    anchor: Option<usize>,
    /// (device, number of rows) the indices refer to.
    owner: (u64, usize),
}

impl Selection {
    /// Forgets the selection if it was made on another table: rows are known by their position.
    pub fn follow(&mut self, dev: u64, len: usize) {
        if self.owner != (dev, len) {
            self.clear();
            self.owner = (dev, len);
        }
    }

    pub fn clear(&mut self) {
        self.rows.clear();
        self.anchor = None;
    }

    pub fn set(&mut self, rows: impl IntoIterator<Item = usize>) {
        self.rows = rows.into_iter().collect();
        self.anchor = None;
    }

    /// Rows from the anchor to `i`, in the order shown.
    fn range(order: &[usize], a: usize, i: usize) -> Vec<usize> {
        let at = |x| order.iter().position(|&r| r == x);
        match (at(a), at(i)) {
            (Some(p), Some(q)) => order[p.min(q)..=p.max(q)].to_vec(),
            _ => vec![i],
        }
    }

    /// The check box of a row: toggles it; with Shift, ticks everything since the last one.
    pub fn check(&mut self, i: usize, shift: bool, order: &[usize]) {
        match self.anchor.filter(|_| shift) {
            Some(a) => self.rows.extend(Self::range(order, a, i)),
            None => {
                if !self.rows.remove(&i) {
                    self.rows.insert(i);
                }
                self.anchor = Some(i);
            }
        }
    }

    /// A click on the row itself, as in a file manager.
    pub fn click(&mut self, i: usize, shift: bool, cmd: bool, order: &[usize]) {
        match self.anchor.filter(|_| shift) {
            Some(a) => {
                if !cmd {
                    self.rows.clear();
                }
                self.rows.extend(Self::range(order, a, i));
            }
            None if cmd => self.check(i, false, order),
            None => {
                self.rows = BTreeSet::from([i]);
                self.anchor = Some(i);
            }
        }
    }
}

/// Criteria of "select by": every filled field must match.
#[derive(Default, Clone)]
pub struct Criteria {
    /// Empty: every zone.
    pub zone: String,
    /// Addresses as displayed (with the device numbering); empty: no limit.
    pub from: String,
    pub to: String,
    pub name: String,
}

impl Criteria {
    pub fn is_empty(&self) -> bool {
        self.zone.is_empty() && self.from.trim().is_empty() && self.to.trim().is_empty() && self.name.trim().is_empty()
    }

    /// Rows matching; an empty form matches nothing (never select all by mistake).
    pub fn rows(&self, dev: &Device) -> Vec<usize> {
        if self.is_empty() {
            return vec![];
        }
        let base = dev.conn.address_base.min(1) as u32;
        let limit = |s: &str, or: u32| if s.trim().is_empty() { Some(or) } else { s.trim().parse::<u32>().ok() };
        // a mistyped bound selects nothing
        let (Some(from), Some(to)) = (limit(&self.from, 0), limit(&self.to, u32::MAX)) else { return vec![] };
        let name = self.name.trim().to_lowercase();
        dev.table
            .iter()
            .enumerate()
            .filter(|(_, c)| (self.zone.is_empty() || c.zone == self.zone) && (from..=to).contains(&(c.address as u32 + base)) && c.name.to_lowercase().contains(&name))
            .map(|(i, _)| i)
            .collect()
    }
}

/// Rows read successfully whose value is zero.
pub fn zero_rows(table: &[Check], results: &[CheckResult]) -> Vec<usize> {
    let zero = |c: &Check, r: &CheckResult| {
        r.ok && if c.single_bit().is_some() { r.value.as_deref() == Some("0") } else { !r.raw.is_empty() && r.raw.iter().all(|&w| w == 0) }
    };
    table.iter().zip(results).enumerate().filter(|(_, (c, r))| zero(c, r)).map(|(i, _)| i).collect()
}

/// One deletion, kept to be undone.
pub struct Removed {
    pub dev: u64,
    /// (position it had, row, last value read)
    rows: Vec<(usize, Check, Option<CheckResult>)>,
}

impl Removed {
    pub fn len(&self) -> usize {
        self.rows.len()
    }
}

/// Removes rows and their values. `results` follows the table only when it has the same length.
pub fn remove_rows(dev: u64, table: &mut Vec<Check>, results: Option<&mut Vec<CheckResult>>, idx: &BTreeSet<usize>) -> Removed {
    let mut results = results.filter(|r| r.len() == table.len());
    let len = table.len();
    let mut rows: Vec<_> = idx.iter().rev().filter(|&&i| i < len).map(|&i| (i, table.remove(i), results.as_mut().map(|r| r.remove(i)))).collect();
    rows.reverse();
    Removed { dev, rows }
}

/// Puts deleted rows back where they were.
pub fn restore_rows(table: &mut Vec<Check>, results: Option<&mut Vec<CheckResult>>, removed: Removed) {
    // values come back only if every row has one
    let mut results = results.filter(|r| r.len() == table.len() && removed.rows.iter().all(|x| x.2.is_some()));
    for (i, c, r) in removed.rows {
        let at = i.min(table.len());
        table.insert(at, c);
        if let (Some(all), Some(r)) = (results.as_mut(), r) {
            all.insert(at, r);
        }
    }
}

pub fn remember(undo: &mut Vec<Removed>, r: Removed) {
    if undo.len() == UNDO_MAX {
        undo.remove(0);
    }
    undo.push(r);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(n: u16) -> Vec<Check> {
        (0..n).map(|a| serde_json::from_value(serde_json::json!({"name": format!("L{a}"), "address": a, "format": "u16"})).unwrap()).collect()
    }

    #[test]
    fn gestures() {
        let mut s = Selection::default();
        s.follow(1, 10);
        let all: Vec<usize> = (0..10).collect();
        s.click(2, false, false, &all);
        s.click(5, true, false, &all);
        assert_eq!(s.rows.iter().copied().collect::<Vec<_>>(), [2, 3, 4, 5]);
        s.click(8, false, true, &all);
        s.click(3, false, true, &all);
        assert_eq!(s.rows.iter().copied().collect::<Vec<_>>(), [2, 4, 5, 8]);
        s.click(0, false, false, &all);
        assert_eq!(s.rows.len(), 1);
        s.check(4, false, &all);
        s.check(6, true, &all);
        assert_eq!(s.rows.iter().copied().collect::<Vec<_>>(), [0, 4, 5, 6]);
        // sorted or folded: Shift takes what is between on screen
        s.click(7, false, false, &[7, 1, 4]);
        s.click(4, true, false, &[7, 1, 4]);
        assert_eq!(s.rows.iter().copied().collect::<Vec<_>>(), [1, 4, 7]);
        // another table, or rows added: the positions no longer mean anything
        s.follow(1, 11);
        assert!(s.rows.is_empty());
    }

    #[test]
    fn delete_then_undo_gives_the_same_table() {
        let mut t = rows(6);
        let before = t.clone();
        let removed = remove_rows(1, &mut t, None, &BTreeSet::from([0, 3, 5]));
        assert_eq!((removed.len(), t.iter().map(|c| c.address).collect::<Vec<_>>()), (3, vec![1, 2, 4]));
        restore_rows(&mut t, None, removed);
        assert_eq!(t, before);
    }

    #[test]
    fn criteria_combine_and_never_select_all_by_mistake() {
        let mut d: Device = serde_json::from_value(serde_json::json!({"id": 1, "name": "d", "conn": {"link": "tcp", "host": "h", "port": 502, "serial": "", "baud": 9600, "parity": "none", "unit": 1, "timeout_ms": 500}, "table": []})).unwrap();
        d.table = rows(6);
        d.table[4].zone = "coil".into();
        let mut c = Criteria::default();
        assert!(c.rows(&d).is_empty());
        (c.from, c.to) = ("2".into(), "4".into());
        assert_eq!(c.rows(&d), [2, 3, 4]);
        c.zone = "holding".into();
        assert_eq!(c.rows(&d), [2, 3]);
        c.to = "x".into();
        assert!(c.rows(&d).is_empty());
    }
}
