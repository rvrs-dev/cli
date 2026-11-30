//! Two to six runs side by side, by the rules the web app's Compare and the MCP server's
//! `compare_runs` follow (`packages/run-view/src/compare-figures.ts` in the app repo): each
//! figure with its distance from the first run, what the runs don't share, and the hop where a
//! path leaves the first one's. Fixtures in `schema/compare/` hold the CLI and the web to the
//! same answers.

use std::collections::BTreeSet;

use serde::Serialize;

use crate::report::{Report, ReportHop};

/// The most runs a comparison holds, as the web's Compare.
pub const MOST: usize = 6;

/// One run's value of a figure, and how far it is from the first run's.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Cell {
    pub text: String,
    pub delta: Option<String>,
}

/// A figure across the runs. A run that didn't measure it has no cell.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Row {
    pub name: String,
    pub values: Vec<Option<Cell>>,
}

/// The order figures are compared in. A figure not named here follows, in the order it came.
const ORDER: [&str; 10] = [
    "loss", "min", "avg", "max", "jitter", "p50", "p95", "hops", "sent", "received",
];

/// A figure as the web writes it: latency and loss with one decimal, a count with none and with
/// thousands apart, and the unit after it.
pub fn figure(value: f64, unit: Option<&str>) -> String {
    let fraction = value.fract() != 0.0;
    let number = if matches!(unit, Some("ms") | Some("%")) || fraction {
        one_decimal(value)
    } else {
        thousands(value as i64)
    };
    match unit {
        None | Some("") => number,
        Some("%") => format!("{number}%"),
        Some(unit) => format!("{number} {unit}"),
    }
}

/// One decimal as JavaScript's `toFixed(1)` writes it: of the two nearest, the larger when the
/// value lies exactly between them, judged on the value's exact binary expansion. Rust's own
/// formatting picks the even one there, so 1.25 would read 1.2 here and 1.3 on the web.
fn one_decimal(value: f64) -> String {
    let exact = format!("{:.40}", value.abs());
    let (whole, fraction) = exact.split_once('.').unwrap_or((&exact, "0"));
    let mut tenths: u128 =
        whole.parse::<u128>().unwrap_or(0) * 10 + u128::from(fraction.as_bytes()[0] - b'0');
    if fraction.as_bytes()[1] >= b'5' {
        tenths += 1;
    }
    let sign = if value < 0.0 && tenths > 0 { "-" } else { "" };
    format!("{sign}{}.{}", tenths / 10, tenths % 10)
}

fn thousands(value: i64) -> String {
    let digits = value.unsigned_abs().to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            out.push(',');
        }
        out.push(digit);
    }
    if value < 0 {
        format!("-{out}")
    } else {
        out
    }
}

/// The figures of the runs side by side, one row per figure any of them measured. Every cell
/// after the first carries its distance from the first run's, "+1.2 ms", when both measured the
/// figure in the same unit and the distance shows at the figure's precision.
pub fn figures(reports: &[Report]) -> Vec<Row> {
    let mut names: Vec<String> = Vec::new();
    for report in reports {
        for measured in &report.measured {
            if !names.contains(&measured.name) {
                names.push(measured.name.clone());
            }
        }
    }
    let rank = |name: &str| {
        ORDER
            .iter()
            .position(|known| *known == name)
            .unwrap_or(ORDER.len())
    };
    names.sort_by_key(|name| rank(name));
    let base = reports.first();
    names
        .into_iter()
        .map(|name| {
            let first = base.and_then(|report| report.measured.iter().find(|m| m.name == name));
            let values = reports
                .iter()
                .enumerate()
                .map(|(index, report)| {
                    let found = report.measured.iter().find(|m| m.name == name)?;
                    // An AS number is a name, so it takes no separator and no distance.
                    if name.ends_with("asn") {
                        return Some(Cell {
                            text: format!("AS{}", found.value),
                            delta: None,
                        });
                    }
                    let unit = found.unit.as_deref();
                    let text = figure(found.value, unit);
                    let same_unit = first.is_some_and(|first| first.unit.as_deref() == unit);
                    if index == 0 || !same_unit {
                        return Some(Cell { text, delta: None });
                    }
                    let distance = found.value - first.map_or(0.0, |first| first.value);
                    let shown = figure(distance.abs(), unit);
                    let delta = (shown != figure(0.0, unit)).then(|| {
                        format!("{}{shown}", if distance > 0.0 { '+' } else { '\u{2212}' })
                    });
                    Some(Cell { text, delta })
                })
                .collect();
            Row { name, values }
        })
        .collect()
}

/// The addresses that answered at a hop: its responders where the report lists them, else the
/// one address it has. Empty for a hop that didn't answer.
fn answered(hop: &ReportHop) -> BTreeSet<&str> {
    match &hop.responders {
        Some(responders) if !responders.is_empty() => responders
            .iter()
            .map(|responder| responder.address.as_str())
            .collect(),
        _ => hop.address.as_deref().into_iter().collect(),
    }
}

/// Where a path leaves the first run's: the first TTL at which both runs got replies and no
/// address answered in both, or at which one path goes on after the other ended. `Some(None)`
/// when no hop differs, `None` when either run has no path. A hop that didn't answer in one run
/// says nothing about the path, so it is passed over. Two runs whose hop answered from A and B,
/// and from B, are on one path there.
pub fn path_change(base: Option<&[ReportHop]>, other: Option<&[ReportHop]>) -> Option<Option<u8>> {
    let (base, other) = (base?, other?);
    if base.is_empty() || other.is_empty() {
        return None;
    }
    let last = base.iter().chain(other).map(|hop| hop.ttl).max()?;
    for ttl in 1..=last {
        let a = base.iter().find(|hop| hop.ttl == ttl);
        let b = other.iter().find(|hop| hop.ttl == ttl);
        let (Some(a), Some(b)) = (a, b) else {
            return Some(Some(ttl));
        };
        let (x, y) = (answered(a), answered(b));
        if !x.is_empty() && !y.is_empty() && x.is_disjoint(&y) {
            return Some(Some(ttl));
        }
    }
    Some(None)
}

/// How a run sent its probes, in a heading: "TCP 443", "TOS 184". None for plain ICMP echo.
pub fn probe_words(report: &Report) -> Option<String> {
    let probe = report.probe.as_ref()?;
    let mut words = Vec::new();
    if probe.protocol != "icmp" && !probe.protocol.is_empty() {
        words.push(match probe.port {
            Some(port) => format!("{} {port}", probe.protocol.to_uppercase()),
            None => probe.protocol.to_uppercase(),
        });
    }
    if let Some(tos) = probe.tos {
        words.push(format!("TOS {tos}"));
    }
    (!words.is_empty()).then(|| words.join(" \u{00B7} "))
}

/// A run's name in a comparison, as the web writes it: the tool and the target, then how the
/// probes went where that isn't ICMP echo with a TOS byte of 0. "MTR www.example.net · TCP 443".
pub fn name(report: &Report) -> String {
    let tool = match report.tool.as_str() {
        "Traceroute" => "traceroute".to_string(),
        "Ping" => "ping".to_string(),
        other => other.to_string(),
    };
    let mut parts = vec![format!("{tool} {}", report.target)];
    parts.extend(probe_words(report));
    parts.join(" \u{00B7} ")
}

/// What the runs don't share, in the words of MCP's `compare_runs` and in its order, with `probe`
/// after them: the protocol, port or TOS byte the probes had.
pub fn differs(reports: &[Report], origins: &[String]) -> Vec<&'static str> {
    let sent = |report: &Report| report.figure("sent");
    let keys: [(&'static str, Box<dyn Fn(usize, &Report) -> String>); 7] = [
        ("tool", Box::new(|_, report| report.tool.to_lowercase())),
        ("target", Box::new(|_, report| report.target.to_lowercase())),
        (
            "address",
            Box::new(|_, report| format!("{:?}", report.address)),
        ),
        (
            "family",
            Box::new(|_, report| format!("{:?}", report.family)),
        ),
        (
            "origin",
            Box::new(|index, _| origins.get(index).cloned().unwrap_or_default()),
        ),
        (
            "count",
            Box::new(move |_, report| format!("{:?}", sent(report))),
        ),
        (
            "probe",
            Box::new(|_, report| format!("{:?}", probe_words(report))),
        ),
    ];
    keys.iter()
        .filter(|(_, key)| {
            let seen: BTreeSet<String> = reports
                .iter()
                .enumerate()
                .map(|(index, report)| key(index, report))
                .collect();
            seen.len() > 1
        })
        .map(|(name, _)| *name)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::{Measurement, ReportResponder};

    fn hop(ttl: u8, address: Option<&str>, responders: &[&str]) -> ReportHop {
        let mut hop: ReportHop = serde_json::from_value(serde_json::json!({ "ttl": ttl })).unwrap();
        hop.address = address.map(str::to_string);
        if !responders.is_empty() {
            hop.responders = Some(
                responders
                    .iter()
                    .map(|address| ReportResponder {
                        address: address.to_string(),
                        hostname: None,
                        asn: None,
                        network: None,
                        exchange: None,
                        received: 10,
                    })
                    .collect(),
            );
        }
        hop
    }

    #[test]
    fn figures_carry_their_distance_from_the_first_run() {
        let report = |avg: f64, loss: f64, sent: f64| {
            let mut report: Report = serde_json::from_slice(
                &std::fs::read(
                    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("../../schema/fixtures/mtr.json"),
                )
                .unwrap(),
            )
            .unwrap();
            report.measured = vec![
                Measurement {
                    name: "sent".into(),
                    value: sent,
                    unit: None,
                },
                Measurement {
                    name: "avg".into(),
                    value: avg,
                    unit: Some("ms".into()),
                },
                Measurement {
                    name: "loss".into(),
                    value: loss,
                    unit: Some("%".into()),
                },
            ];
            report
        };
        let rows = figures(&[report(12.5, 0.0, 1200.0), report(13.75, 0.0, 1210.0)]);
        let names: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(names, ["loss", "avg", "sent"]);
        assert_eq!(rows[0].values[1].as_ref().unwrap().delta, None);
        let avg = rows[1].values[1].as_ref().unwrap();
        assert_eq!(
            (avg.text.as_str(), avg.delta.as_deref()),
            ("13.8 ms", Some("+1.3 ms"))
        );
        assert_eq!(rows[2].values[0].as_ref().unwrap().text, "1,200");
        assert_eq!(
            rows[2].values[1].as_ref().unwrap().delta.as_deref(),
            Some("+10")
        );
        let lower = figures(&[report(12.5, 0.0, 10.0), report(11.0, 0.0, 10.0)]);
        assert_eq!(
            lower[1].values[1].as_ref().unwrap().delta.as_deref(),
            Some("\u{2212}1.5 ms")
        );
    }

    /// The cases in `schema/compare/`, a copy of the web app's `packages/run-view/fixtures/compare`:
    /// the CLI and the web give the same figures, names and path changes.
    #[test]
    fn the_web_and_the_cli_compare_alike() {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schema/compare");
        let mut names: Vec<_> = std::fs::read_dir(&folder)
            .unwrap()
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .filter(|name| name.ends_with(".json"))
            .collect();
        names.sort();
        assert!(names.len() >= 6);
        for file in names {
            let case: serde_json::Value =
                serde_json::from_slice(&std::fs::read(folder.join(&file)).unwrap()).unwrap();
            let reports: Vec<Report> = serde_json::from_value(case["reports"].clone()).unwrap();
            let expected = &case["expected"];
            let named: Vec<String> = reports.iter().map(name).collect();
            assert_eq!(serde_json::json!(named), expected["names"], "{file}");
            let rows: Vec<serde_json::Value> = figures(&reports)
                .into_iter()
                .map(|row| serde_json::json!({ "name": row.name, "cells": row.values }))
                .collect();
            assert_eq!(serde_json::json!(rows), expected["figures"], "{file}");
            let changes: Vec<serde_json::Value> = reports
                .iter()
                .skip(1)
                .map(|report| {
                    match path_change(reports[0].hops.as_deref(), report.hops.as_deref()) {
                        None => serde_json::json!("none"),
                        Some(at) => serde_json::json!(at),
                    }
                })
                .collect();
            assert_eq!(
                serde_json::json!(changes),
                expected["pathChanges"],
                "{file}"
            );
        }
    }

    #[test]
    fn one_decimal_rounds_as_javascript_does() {
        for (value, written) in [
            (1.25, "1.3"),
            (1.15, "1.1"),
            (0.05, "0.1"),
            (13.75, "13.8"),
            (2.0, "2.0"),
            (0.04, "0.0"),
            (-1.25, "-1.3"),
        ] {
            assert_eq!(one_decimal(value), written, "{value}");
        }
    }

    #[test]
    fn a_path_parts_where_no_address_answered_in_both() {
        let base = [
            hop(1, Some("10.0.0.1"), &[]),
            hop(2, Some("198.51.100.1"), &[]),
            hop(3, Some("203.0.113.1"), &[]),
        ];
        let same = [
            hop(1, Some("10.0.0.1"), &[]),
            hop(2, Some("198.51.100.1"), &[]),
            hop(3, Some("203.0.113.1"), &[]),
        ];
        assert_eq!(path_change(Some(&base), Some(&same)), Some(None));
        let other = [
            hop(1, Some("10.0.0.1"), &[]),
            hop(2, Some("198.51.100.9"), &[]),
            hop(3, Some("203.0.113.1"), &[]),
        ];
        assert_eq!(path_change(Some(&base), Some(&other)), Some(Some(2)));
        // A, B in one run and B in the other: one path at that hop.
        let split = [
            hop(1, Some("10.0.0.1"), &[]),
            hop(2, Some("198.51.100.9"), &["198.51.100.9", "198.51.100.1"]),
            hop(3, Some("203.0.113.1"), &[]),
        ];
        assert_eq!(path_change(Some(&base), Some(&split)), Some(None));
        // A silent hop says nothing. A longer path parts where the shorter ended.
        let silent = [
            hop(1, Some("10.0.0.1"), &[]),
            hop(2, None, &[]),
            hop(3, Some("203.0.113.1"), &[]),
            hop(4, Some("203.0.113.9"), &[]),
        ];
        assert_eq!(path_change(Some(&base), Some(&silent)), Some(Some(4)));
        assert_eq!(path_change(Some(&base), None), None);
    }

    #[test]
    fn a_heading_names_a_probe_that_isnt_icmp_echo() {
        let path = |name: &str| {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../schema/fixtures")
                .join(name)
        };
        let tcp: Report =
            serde_json::from_slice(&std::fs::read(path("mtr.tcp.json")).unwrap()).unwrap();
        let icmp: Report =
            serde_json::from_slice(&std::fs::read(path("mtr.json")).unwrap()).unwrap();
        assert_eq!(
            probe_words(&tcp).as_deref(),
            Some("TCP 443 \u{00B7} TOS 184")
        );
        assert_eq!(probe_words(&icmp), None);
        let origins = vec!["this device".to_string(), "this device".to_string()];
        let differs = differs(&[icmp, tcp], &origins);
        assert!(differs.contains(&"probe"), "{differs:?}");
        assert!(!differs.contains(&"origin"));
    }
}
