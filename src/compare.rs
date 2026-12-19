//! Comparaison avant / après de valeurs lues (texte affiché → nombre quand c'est possible).

/// Écart entre deux valeurs : différence absolue et pourcentage (absent si la valeur d'avant est nulle).
#[derive(Debug, Clone, PartialEq)]
pub struct Delta {
    pub abs: f64,
    pub pct: Option<f64>,
}

fn num(s: &str) -> Option<f64> {
    s.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

/// Écart numérique, si les deux valeurs sont des nombres.
pub fn delta(before: &str, now: &str) -> Option<Delta> {
    let (b, n) = (num(before)?, num(now)?);
    let abs = n - b;
    Some(Delta { abs, pct: if b != 0.0 { Some(abs / b.abs() * 100.0) } else { None } })
}

/// La valeur a-t-elle changé ? Tolérance relative de 1e-6 pour les nombres, égalité du texte sinon.
pub fn changed(before: &str, now: &str) -> bool {
    match (num(before), num(now)) {
        (Some(b), Some(n)) => (n - b).abs() > 1e-6 * b.abs().max(1.0),
        _ => before != now,
    }
}

/// « +1.5 », « -2 », « 0 » : écart signé, sans zéros inutiles.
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
