//! Device report: last values read, exported as JSON, CSV or plain text.

use crate::prefs::tr;
use crate::project::Device;
use crate::verify::CheckResult;
use serde::Serialize;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize)]
pub struct ReportRow {
    pub name: String,
    pub group: String,
    pub zone: String,
    pub address: u16,
    pub format: String,
    pub value: String,
    pub unit: String,
    pub raw: String,
    pub ok: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct DeviceReport {
    pub device: String,
    pub connection: String,
    /// Generation date, UTC (YYYY-MM-DD hh:mm:ss).
    pub generated_utc: String,
    pub rows: Vec<ReportRow>,
}

/// "2026-12-18 07:05:09" in UTC, without a date library.
pub fn utc_string(t: SystemTime) -> String {
    let secs = t.duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let (days, rem) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    // Howard Hinnant's civil_from_days
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}", rem / 3600, rem % 3600 / 60, rem % 60)
}

/// Builds the report from the table and the last values read (row `i` ↔ result `i`).
pub fn build(dev: &Device, results: &[CheckResult], at: SystemTime) -> DeviceReport {
    let rows = dev
        .table
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let r = results.get(i);
            ReportRow {
                name: c.name.clone(),
                group: c.group.clone(),
                zone: c.zone.clone(),
                address: c.address,
                format: c.format.label().to_string(),
                value: r.and_then(|r| r.value.clone()).unwrap_or_default(),
                unit: c.unit.clone(),
                raw: r.map(|r| r.raw.iter().map(|w| format!("{w:04X}")).collect::<Vec<_>>().join(" ")).unwrap_or_default(),
                ok: r.map(|r| r.ok).unwrap_or(false),
                detail: r.map(|r| if r.ok { String::new() } else { r.detail.clone() }).unwrap_or_else(|| tr("non lu", "not read").into()),
            }
        })
        .collect();
    DeviceReport { device: dev.name.clone(), connection: dev.conn.label(), generated_utc: utc_string(at), rows }
}

fn csv_cell(s: &str) -> String {
    if s.contains([';', '"', '\n']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

impl DeviceReport {
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    /// Semicolon-separated, as Excel expects with French and most European settings.
    pub fn to_csv(&self) -> String {
        let mut s = String::from(tr("nom;groupe;zone;adresse;format;valeur;unite;brut;etat;detail\n", "name;group;zone;address;format;value;unit;raw;status;detail\n"));
        for r in &self.rows {
            let line = [&r.name, &r.group, &r.zone, &r.address.to_string(), &r.format, &r.value, &r.unit, &r.raw, &(if r.ok { "OK" } else { tr("ECHEC", "FAIL") }).to_string(), &r.detail];
            s.push_str(&line.iter().map(|c| csv_cell(c)).collect::<Vec<_>>().join(";"));
            s.push('\n');
        }
        s
    }

    /// Plain text with aligned columns.
    pub fn to_text(&self) -> String {
        let mut s = format!("{}\n{}\n{} {} (UTC)\n\n", self.device, self.connection, tr("Généré le", "Generated on"), self.generated_utc);
        let w = self.rows.iter().map(|r| r.name.chars().count()).max().unwrap_or(4).max(4);
        for r in &self.rows {
            let val = if r.value.is_empty() { "—".to_string() } else if r.unit.is_empty() { r.value.clone() } else { format!("{} {}", r.value, r.unit) };
            let mark = if r.ok { "OK   " } else if r.detail == "non lu" || r.detail == "not read" { "—    " } else { tr("ÉCHEC", "FAIL ") };
            s.push_str(&format!("{mark} {:<w$}  {:>8} @{:<5} {}{}\n", r.name, r.zone, r.address, val, if r.detail.is_empty() { String::new() } else { format!("  ({})", r.detail) }, w = w));
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{Conn, Device};
    use crate::verify::Check;

    #[test]
    fn utc_dates() {
        assert_eq!(utc_string(UNIX_EPOCH), "1970-01-01 00:00:00");
        assert_eq!(utc_string(UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000)), "2023-11-14 22:13:20");
        assert_eq!(utc_string(UNIX_EPOCH + std::time::Duration::from_secs(951_782_400)), "2000-02-29 00:00:00");
    }

    #[test]
    fn report_formats() {
        let mut dev = Device { id: 1, name: "UC4".into(), conn: Conn::default(), identity: None, notes: String::new(), from_scan: false, table: vec![], groups: vec![] };
        let mut c: Check = serde_json::from_str(r#"{"name":"Tension; L1","address":0,"format":"f32","unit":"V"}"#).unwrap();
        c.group = "Mesures".into();
        dev.table.push(c);
        let res = [CheckResult { name: "x".into(), address: 0, raw: vec![0x4348, 0], value: Some("200".into()), ok: true, detail: "lisible".into() }];
        let r = build(&dev, &res, UNIX_EPOCH);
        assert!(r.to_csv().contains("\"Tension; L1\";Mesures;holding;0;float32;200;V;4348 0000;OK;"));
        assert!(r.to_json().contains("\"value\": \"200\""));
        assert!(r.to_text().contains("200 V"));
        let r2 = build(&dev, &[], UNIX_EPOCH);
        assert!(r2.to_text().contains("non lu"));
    }
}
