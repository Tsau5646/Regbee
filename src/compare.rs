//! Before/after comparison of read values (displayed text, compared as numbers when possible).

/// Gap between two values: absolute difference and percentage (none when the old value is zero).
#[derive(Debug, Clone, PartialEq)]
pub struct Delta {
    pub abs: f64,
    pub pct: Option<f64>,
}

fn num(s: &str) -> Option<f64> {
    s.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

/// Numeric gap, if both values are numbers.
pub fn delta(before: &str, now: &str) -> Option<Delta> {
    let (b, n) = (num(before)?, num(now)?);
    let abs = n - b;
    Some(Delta { abs, pct: if b != 0.0 { Some(abs / b.abs() * 100.0) } else { None } })
}

/// Relative tolerance of 1e-6 for numbers, exact text otherwise.
pub fn changed(before: &str, now: &str) -> bool {
    match (num(before), num(now)) {
        (Some(b), Some(n)) => (n - b).abs() > 1e-6 * b.abs().max(1.0),
        _ => before != now,
    }
}

/// "+1.5", "-2", "0": signed difference without trailing zeros.
pub fn fmt_signed(v: f64) -> String {
    let s = format!("{:.6}", v);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    let s = if s == "-0" || s.is_empty() { "0" } else { s };
    if v > 0.0 && s != "0" { format!("+{s}") } else { s.to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_text() {
        assert!(!changed("50", "50.0000001"));
        assert!(changed("50", "50.5"));
        assert!(changed("ON", "OFF"));
        assert!(!changed("ON", "ON"));
        let d = delta("200", "210").unwrap();
        assert_eq!(d.abs, 10.0);
        assert_eq!(d.pct, Some(5.0));
        assert_eq!(delta("0", "3").unwrap().pct, None);
        assert!(delta("a", "3").is_none());
        assert_eq!(fmt_signed(10.0), "+10");
        assert_eq!(fmt_signed(-2.5), "-2.5");
        assert_eq!(fmt_signed(0.0), "0");
    }
}
