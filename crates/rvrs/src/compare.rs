//! `rvrs compare`: two to six runs side by side, by the web's rules (`rvrs_core::compare`). The
//! first run is the baseline. `--json` prints the shape of the MCP server's `compare_runs`.

use std::process::ExitCode;

use rvrs_core::compare::{self, Row};
use rvrs_core::history::History;
use rvrs_core::model::{groups, Run};
use rvrs_core::report::Report;
use serde_json::{json, Value};

use crate::style::{visible_width, ColorChoice, Style};
use crate::{fail, usage};

/// The words of what the runs don't share, as the MCP server writes them.
fn differ_words(field: &str) -> &str {
    match field {
        "address" => "destination address",
        "family" => "IP family",
        "count" => "probe count",
        "probe" => "probe",
        other => other,
    }
}

struct Flags {
    json: bool,
    color: ColorChoice,
    last: Option<usize>,
    ids: Vec<String>,
}

fn flags(arguments: &[String]) -> Result<Flags, String> {
    let mut flags = Flags {
        json: false,
        color: ColorChoice::Auto,
        last: None,
        ids: Vec::new(),
    };
    let mut index = 0;
    while index < arguments.len() {
        let argument = arguments[index].as_str();
        index += 1;
        let (name, inline) = match argument.split_once('=') {
            Some((name, value)) => (name, Some(value.to_string())),
            None => (argument, None),
        };
        let mut value = |flag: &str| -> Result<String, String> {
            match &inline {
                Some(value) => Ok(value.clone()),
                None => {
                    index += 1;
                    arguments
                        .get(index - 1)
                        .cloned()
                        .ok_or_else(|| format!("{flag} needs a value."))
                }
            }
        };
        match name {
            "--json" => flags.json = true,
            "--color" => {
                let given = value("--color")?;
                flags.color = ColorChoice::parse(&given).ok_or_else(|| {
                    format!("--color takes auto, always or never, and \u{201C}{given}\u{201D} is none of them.")
                })?;
            }
            "--last" => {
                let given = value("--last")?;
                let count: usize = given
                    .parse()
                    .ok()
                    .filter(|count| (2..=compare::MOST).contains(count))
                    .ok_or_else(|| "--last takes 2 to 6 runs.".to_string())?;
                flags.last = Some(count);
            }
            other if other.starts_with('-') => {
                return Err(format!(
                "rvrs compare has no flag {other}. It takes run ids, --last, --json and --color."
            ))
            }
            other => flags.ids.push(other.to_string()),
        }
    }
    Ok(flags)
}

pub fn run(arguments: &[String]) -> ExitCode {
    let flags = match flags(arguments) {
        Ok(flags) => flags,
        Err(message) => return usage(&message),
    };
    let history = History::open();
    let saved = History::saved();
    let runs: Vec<&Run> = match (flags.last, flags.ids.is_empty()) {
        (Some(_), false) => {
            return usage("rvrs compare takes run ids or --last, not both.");
        }
        (Some(count), true) => history.runs.iter().take(count).rev().collect(),
        (None, true) => {
            return usage(
                "rvrs compare needs two to six runs: their ids, or --last 2. List them with rvrs history.",
            )
        }
        (None, false) => {
            let mut found = Vec::new();
            for id in &flags.ids {
                match history.find(id).or_else(|| saved.find(id)) {
                    Some(run) => found.push(run),
                    None => {
                        return fail(&format!(
                            "No run in history has the id \u{201C}{id}\u{201D}. List them with rvrs history."
                        ))
                    }
                }
            }
            found
        }
    };
    if runs.len() < 2 {
        return match flags.last {
            Some(_) => fail("rvrs compare needs two runs or more, and history has fewer."),
            None => usage("rvrs compare needs two to six runs: their ids, or --last 2."),
        };
    }
    if runs.len() > compare::MOST {
        return usage("rvrs compare takes six runs at most.");
    }
    if let Some(other) = runs.iter().find(|run| run.tool != runs[0].tool) {
        return fail(&format!(
            "rvrs compare takes runs of one tool, and {} is {} while {} is {}.",
            short(&runs[0].id),
            kind(runs[0]),
            short(&other.id),
            kind(other)
        ));
    }
    let reports: Vec<Report> = runs.iter().map(|run| Report::of(run)).collect();
    let origins: Vec<String> = runs.iter().map(|run| origin(run)).collect();
    let rows = compare::figures(&reports);
    let differs = compare::differs(&reports, &origins);
    let paths: Vec<(usize, Option<u8>)> = reports
        .iter()
        .enumerate()
        .skip(1)
        .filter_map(|(index, report)| {
            compare::path_change(reports[0].hops.as_deref(), report.hops.as_deref())
                .map(|at| (index, at))
        })
        .collect();
    if flags.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&as_json(
                &runs, &reports, &origins, &differs, &rows, &paths
            ))
            .unwrap_or_default()
        );
        return ExitCode::SUCCESS;
    }
    let style = Style::detect(flags.color);
    for line in lines(&runs, &reports, &origins, &differs, &rows, &paths, style) {
        println!("{line}");
    }
    ExitCode::SUCCESS
}

/// What a run is, with its article: "an MTR", "a ping".
fn kind(run: &Run) -> &'static str {
    use rvrs_core::model::Tool;
    match run.tool {
        Tool::Traceroute => "a traceroute",
        Tool::Mtr => "an MTR",
        Tool::Ping => "a ping",
        Tool::Dns => "a DNS lookup",
        Tool::Bgp => "a BGP lookup",
        Tool::Iperf3 => "an iperf3 test",
    }
}

fn short(id: &str) -> &str {
    &id[..id.len().min(rvrs_core::model::SHORT_ID)]
}

/// Where a run was made from, as a comparison tells runs apart: the node, the install the account
/// handed it from, or this device.
fn origin(run: &Run) -> String {
    let report = run.report.as_deref();
    report
        .and_then(|report| report.origin.node.clone())
        .or_else(|| run.from.clone())
        .unwrap_or_else(|| "this device".to_string())
}

fn as_json(
    runs: &[&Run],
    reports: &[Report],
    origins: &[String],
    differs: &[&str],
    rows: &[Row],
    paths: &[(usize, Option<u8>)],
) -> Value {
    json!({
        "runs": runs.iter().zip(reports).zip(origins).map(|((run, report), origin)| json!({
            "id": run.id,
            "tool": report.tool,
            "target": report.target,
            "outcome": report.outcome,
            "summary": report.summary,
            "startedAt": report.started_at,
            "origin": { "kind": report.origin.kind, "name": origin },
            "address": report.address,
            "family": report.family,
            "probe": report.probe,
        })).collect::<Vec<_>>(),
        "differs": differs,
        "figures": rows,
        "paths": paths.iter().map(|(index, at)| json!({ "id": runs[*index].id, "partsAt": at })).collect::<Vec<_>>(),
    })
}

/// The networks a run crossed, in order: "AS3292 › NL-ix · IX › AS24940".
fn networks(run: &Run) -> String {
    let named: Vec<String> = groups(run)
        .iter()
        .filter_map(|group| match (group.exchange, group.network) {
            (Some(exchange), _) => Some(exchange.label()),
            (None, Some(network)) => Some(network.label()),
            (None, None) => None,
        })
        .collect();
    named.join(" \u{203A} ")
}

fn lines(
    runs: &[&Run],
    reports: &[Report],
    origins: &[String],
    differs: &[&str],
    rows: &[Row],
    paths: &[(usize, Option<u8>)],
    style: Style,
) -> Vec<String> {
    let mut out = vec![format!(
        "{} {}  {} runs",
        style.bold("//"),
        style.dim("compare"),
        runs.len()
    )];
    out.push(String::new());
    for (index, ((run, report), origin)) in runs.iter().zip(reports).zip(origins).enumerate() {
        let mut facts = vec![report.tool.clone(), report.target.clone()];
        facts.extend(compare::probe_words(report));
        facts.push(origin.clone());
        facts.push(
            rvrs_core::format::iso8601(run.started_at)
                .replace('T', " ")
                .replace('Z', " UTC"),
        );
        let lead = if index == 0 { "Baseline" } else { "" };
        out.push(format!(
            "{:>2}  {}  {}  {}",
            index + 1,
            style.dim(short(&run.id)),
            facts.join(" \u{00B7} "),
            style.dim(lead)
        ));
    }
    if !differs.is_empty() {
        let words: Vec<&str> = differs.iter().map(|field| differ_words(field)).collect();
        out.push(String::new());
        out.push(style.yellow(&format!("They differ in {}.", words.join(", "))));
    }

    // The figures, a column per run.
    out.push(String::new());
    let name_width = rows
        .iter()
        .map(|row| row.name.len())
        .max()
        .unwrap_or(0)
        .max(4);
    let cell = |value: &Option<compare::Cell>| -> String {
        match value {
            Some(cell) => match &cell.delta {
                Some(delta) => format!("{} {}", cell.text, style.dim(delta)),
                None => cell.text.clone(),
            },
            None => style.dim("\u{2013}"),
        }
    };
    let widths: Vec<usize> = (0..runs.len())
        .map(|column| {
            rows.iter()
                .map(|row| visible_width(&cell(&row.values[column])))
                .max()
                .unwrap_or(0)
                .max(2)
        })
        .collect();
    let mut head = " ".repeat(name_width);
    for (column, width) in widths.iter().enumerate() {
        head.push_str(&format!("  {:<width$}", column + 1));
    }
    out.push(style.dim(head.trim_end()));
    for row in rows {
        let mut line = format!("{:<name_width$}", row.name);
        for (column, width) in widths.iter().enumerate() {
            let text = cell(&row.values[column]);
            let padding = width.saturating_sub(visible_width(&text));
            line.push_str(&format!("  {text}{}", " ".repeat(padding)));
        }
        out.push(line.trim_end().to_string());
    }

    // The paths: the networks each crossed, and where each leaves the baseline's.
    let crossed: Vec<String> = runs.iter().map(|run| networks(run)).collect();
    if crossed.iter().any(|line| !line.is_empty()) {
        out.push(String::new());
        for (index, line) in crossed.iter().enumerate() {
            if !line.is_empty() {
                out.push(format!("{:>2}  {line}", index + 1));
            }
        }
    }
    if !paths.is_empty() {
        out.push(String::new());
        for (index, at) in paths {
            out.push(match at {
                Some(ttl) => format!("Run {} leaves the baseline's path at hop {ttl}.", index + 1),
                None => format!("Run {} takes the baseline's path.", index + 1),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Run {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../schema/fixtures")
            .join(name);
        let report: Report = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        Run::from_report(&report, &report.id, None).unwrap()
    }

    #[test]
    fn two_runs_read_as_the_baseline_and_how_the_other_differs() {
        let icmp = fixture("mtr.json");
        let tcp = fixture("mtr.tcp.json");
        let runs = [&icmp, &tcp];
        let reports: Vec<Report> = runs.iter().map(|run| Report::of(run)).collect();
        let origins = vec!["this device".to_string(), "this device".to_string()];
        let differs = compare::differs(&reports, &origins);
        let rows = compare::figures(&reports);
        let paths = vec![(
            1,
            compare::path_change(reports[0].hops.as_deref(), reports[1].hops.as_deref()).unwrap(),
        )];
        let text = lines(
            &runs,
            &reports,
            &origins,
            &differs,
            &rows,
            &paths,
            Style::PLAIN,
        )
        .join("\n");
        assert!(text.contains("Baseline"), "{text}");
        assert!(text.contains("TCP 443 \u{00B7} TOS 184"), "{text}");
        assert!(text.contains("They differ in "), "{text}");
        assert!(text.contains("Run 2 "), "{text}");
        let value = as_json(&runs, &reports, &origins, &differs, &rows, &paths);
        assert_eq!(value["runs"].as_array().unwrap().len(), 2);
        assert!(value["differs"]
            .as_array()
            .unwrap()
            .contains(&json!("probe")));
        assert_eq!(value["paths"][0]["id"], json!(tcp.id));
    }
}
