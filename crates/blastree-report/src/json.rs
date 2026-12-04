//! JSON output, schema version 1 (SPEC §5.7).

use crate::model::AnalysisReport;

/// Pretty-printed JSON, ending with a newline.
pub fn render_json(report: &AnalysisReport) -> String {
    let mut out = serde_json::to_string_pretty(report).expect("report serializes");
    out.push('\n');
    out
}
