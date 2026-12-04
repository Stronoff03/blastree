//! SARIF 2.1.0 output (SPEC §10.7). Typed structs keep the field order fixed
//! and leave out timestamps and absolute paths.

use serde::Serialize;

use crate::{
    findings::{Rule, findings},
    model::AnalysisReport,
    text::uri_encode,
};

const SCHEMA: &str = "https://json.schemastore.org/sarif-2.1.0.json";

#[derive(Serialize)]
struct Log<'a> {
    #[serde(rename = "$schema")]
    schema: &'static str,
    version: &'static str,
    runs: Vec<Run<'a>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Run<'a> {
    tool: Tool<'a>,
    results: Vec<SarifResult>,
}

#[derive(Serialize)]
struct Tool<'a> {
    driver: Driver<'a>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Driver<'a> {
    name: &'static str,
    version: &'a str,
    semantic_version: &'a str,
    rules: Vec<RuleDescriptor>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RuleDescriptor {
    id: &'static str,
    name: &'static str,
    short_description: Text,
    full_description: Text,
    default_configuration: Configuration,
}

#[derive(Serialize)]
struct Configuration {
    level: &'static str,
}

#[derive(Serialize)]
struct Text {
    text: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SarifResult {
    rule_id: &'static str,
    rule_index: usize,
    level: &'static str,
    message: Text,
    locations: Vec<SarifLocation>,
    partial_fingerprints: Fingerprints,
    properties: Properties,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SarifLocation {
    physical_location: PhysicalLocation,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PhysicalLocation {
    artifact_location: ArtifactLocation,
    region: Region,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ArtifactLocation {
    uri: String,
    uri_base_id: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Region {
    start_line: u32,
    end_line: u32,
}

#[derive(Serialize)]
struct Fingerprints {
    #[serde(rename = "blastree/v1")]
    blastree: String,
}

#[derive(Serialize)]
struct Properties {
    #[serde(skip_serializing_if = "Option::is_none")]
    category: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    action: Option<&'static str>,
    symbol: String,
}

/// Renders the report as a SARIF 2.1.0 log, ending with a newline.
pub fn render_sarif(report: &AnalysisReport) -> String {
    let rules = Rule::ALL
        .iter()
        .map(|r| RuleDescriptor {
            id: r.id(),
            name: r.name(),
            short_description: Text {
                text: r.title().to_string(),
            },
            full_description: Text {
                text: r.description().to_string(),
            },
            default_configuration: Configuration {
                level: r.severity().sarif_level(),
            },
        })
        .collect();
    let results = findings(report)
        .into_iter()
        .map(|f| SarifResult {
            rule_id: f.rule.id(),
            rule_index: Rule::ALL.iter().position(|r| *r == f.rule).unwrap_or(0),
            level: f.severity.sarif_level(),
            message: Text { text: f.message },
            locations: vec![SarifLocation {
                physical_location: PhysicalLocation {
                    artifact_location: ArtifactLocation {
                        uri: uri_encode(&f.path),
                        uri_base_id: "%SRCROOT%",
                    },
                    region: Region {
                        start_line: f.start_line.max(1),
                        end_line: f.end_line.max(f.start_line).max(1),
                    },
                },
            }],
            partial_fingerprints: Fingerprints {
                blastree: f.fingerprint,
            },
            properties: Properties {
                category: f.category.map(|c| c.as_str()),
                action: f.action,
                symbol: f.symbol,
            },
        })
        .collect();
    let log = Log {
        schema: SCHEMA,
        version: "2.1.0",
        runs: vec![Run {
            tool: Tool {
                driver: Driver {
                    name: "Blastree",
                    version: &report.tool_version,
                    semantic_version: &report.tool_version,
                    rules,
                },
            },
            results,
        }],
    };
    let mut out = serde_json::to_string_pretty(&log).expect("SARIF serializes");
    out.push('\n');
    out
}
