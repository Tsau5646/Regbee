//! What the table shows, and in which order: sorting and folding groups. The table itself (and what
//! is saved or exported) keeps its order. No drawing here.

use regbee::project::Group;
use regbee::verify::{Check, CheckResult};
use std::cmp::Ordering;
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortBy {
    Name,
    Zone,
    Address,
    Format,
    Group,
    Value,
}

/// One line of the displayed table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    /// Band of a group (empty name: rows without a group) with the rows it holds.
    Header { group: String, rows: Vec<usize>, open: bool },
    Row(usize),
}

/// A click on a column title: ascending, then descending, then the table's own order.
pub fn next_sort(now: Option<(SortBy, bool)>, clicked: SortBy) -> Option<(SortBy, bool)> {
    match now {
        Some((by, true)) if by == clicked => Some((by, false)),
        Some((by, false)) if by == clicked => None,
        _ => Some((clicked, true)),
    }
}

/// "a2" before "a10".
fn natural(a: &str, b: &str) -> Ordering {
    let key = |s: &str| {
        let mut out: Vec<(String, u64)> = vec![];
        let lower = s.to_lowercase();
        let mut chars = lower.chars().peekable();
        while chars.peek().is_some() {
            let (mut text, mut num) = (String::new(), 0u64);
            while let Some(c) = chars.peek().copied().filter(|c| !c.is_ascii_digit()) {
                text.push(c);
                chars.next();
            }
            while let Some(d) = chars.peek().and_then(|c| c.to_digit(10)) {
                num = num.saturating_mul(10).saturating_add(d as u64);
                chars.next();
            }
            out.push((text, num));
        }
        out
    };
    key(a).cmp(&key(b))
}

fn sort_rows(rows: &mut [usize], table: &[Check], results: &[CheckResult], by: SortBy, up: bool) {
    let value = |i: usize| results.get(i).filter(|r| r.ok && results.len() == table.len()).and_then(|r| r.value.as_deref());
    rows.sort_by(|&a, &b| {
        let (x, y) = (&table[a], &table[b]);
        let dir = |o: Ordering| if up { o } else { o.reverse() };
        match by {
            SortBy::Name => dir(natural(&x.name, &y.name)),
            SortBy::Zone => dir((&x.zone, x.address).cmp(&(&y.zone, y.address))),
            SortBy::Address => dir((x.address, &x.zone, x.single_bit()).cmp(&(y.address, &y.zone, y.single_bit()))),
            SortBy::Format => dir(x.format.label().cmp(y.format.label())),
            SortBy::Group => dir(natural(&x.group, &y.group)),
            // numbers, then texts; rows not read stay at the end whatever the direction
            SortBy::Value => match (value(a), value(b)) {
                (Some(p), Some(q)) => dir(match (p.parse::<f64>(), q.parse::<f64>()) {
                    (Ok(m), Ok(n)) => m.total_cmp(&n),
                    (Ok(_), Err(_)) => Ordering::Less,
                    (Err(_), Ok(_)) => Ordering::Greater,
                    _ => natural(p, q),
                }),
                (p, q) => q.is_some().cmp(&p.is_some()),
            },
        }
    });
}

/// Lines to draw. `grouped`: one band per group, in the groups' order, rows without group last.
pub fn lines(table: &[Check], results: &[CheckResult], groups: &[Group], sort: Option<(SortBy, bool)>, grouped: bool, folded: &HashSet<String>) -> Vec<Line> {
    let sorted = |mut rows: Vec<usize>| {
        if let Some((by, up)) = sort {
            sort_rows(&mut rows, table, results, by, up);
        }
        rows
    };
    if !grouped {
        return sorted((0..table.len()).collect()).into_iter().map(Line::Row).collect();
    }
    let known = |name: &str| groups.iter().any(|g| g.name == name);
    let mut out = vec![];
    for name in groups.iter().map(|g| g.name.as_str()).chain([""]) {
        let rows: Vec<usize> = (0..table.len()).filter(|&i| if name.is_empty() { !known(&table[i].group) } else { table[i].group == name }).collect();
        if rows.is_empty() {
            continue;
        }
        let rows = sorted(rows);
        let open = !folded.contains(name);
        out.push(Line::Header { group: name.to_string(), rows: rows.clone(), open });
        if open {
            out.extend(rows.into_iter().map(Line::Row));
        }
    }
    out
}

/// The rows on screen, in the order shown.
pub fn visible(lines: &[Line]) -> Vec<usize> {
    lines.iter().filter_map(|l| if let Line::Row(i) = l { Some(*i) } else { None }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str, address: u16, group: &str) -> Check {
        serde_json::from_value(serde_json::json!({"name": name, "address": address, "format": "u16", "group": group})).unwrap()
    }

    #[test]
    fn sorting_is_natural_and_cycles_back() {
        let t = [row("AI_10", 0, ""), row("AI_2", 5, ""), row("AI_1", 3, "")];
        let order = |s| visible(&lines(&t, &[], &[], s, false, &HashSet::new()));
        assert_eq!(order(Some((SortBy::Name, true))), [2, 1, 0]);
        assert_eq!(order(Some((SortBy::Address, false))), [1, 2, 0]);
        assert_eq!(order(None), [0, 1, 2]);
        let a = next_sort(None, SortBy::Name);
        let b = next_sort(a, SortBy::Name);
        assert_eq!((a, b, next_sort(b, SortBy::Name)), (Some((SortBy::Name, true)), Some((SortBy::Name, false)), None));
    }

    #[test]
    fn groups_fold_and_the_rest_comes_last() {
        let t = [row("a", 0, ""), row("b", 1, "DI"), row("c", 2, "gone"), row("d", 3, "AI"), row("e", 4, "DI")];
        let groups = [Group { name: "AI".into(), color: [0; 3] }, Group { name: "DI".into(), color: [0; 3] }];
        let folded = HashSet::from(["DI".to_string()]);
        let l = lines(&t, &[], &groups, None, true, &folded);
        assert_eq!(l, [
            Line::Header { group: "AI".into(), rows: vec![3], open: true },
            Line::Row(3),
            Line::Header { group: "DI".into(), rows: vec![1, 4], open: false },
            Line::Header { group: String::new(), rows: vec![0, 2], open: true },
            Line::Row(0),
            Line::Row(2),
        ]);
    }
}
