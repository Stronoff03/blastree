//! GitHub check run annotations and their workflow command fallback
//! (SPEC §10.5, §10.6).

use std::fmt::Write as _;

use serde::Serialize;

use crate::{
    findings::{Finding, Severity, findings},
    model::AnalysisReport,
};

/// GitHub accepts at most 50 annotations per check run request.
pub const ANNOTATIONS_PER_REQUEST: usize = 50;

/// Upper bound of annotations sent for one check run.
pub const MAX_ANNOTATIONS: usize = 1000;

/// Workflow commands GitHub shows per step and level.
pub const WORKFLOW_COMMANDS_PER_LEVEL: usize = 10;

/// One check run annotation, in the field names of the GitHub API.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Annotation {
    pub path: String,
    pub start_line: u32,
    pub end_line: u32,
    pub annotation_level: &'static str,
    pub title: String,
    pub message: String,
}

impl Annotation {
    fn from_finding(f: Finding) -> Self {
        Self {
            path: f.path,
            start_line: f.start_line.max(1),
            end_line: f.end_line.max(f.start_line).max(1),
            annotation_level: f.severity.annotation_level(),
            title: format!("{} {}", f.rule.id(), f.rule.title()),
            message: f.message,
        }
    }
}

/// Annotations for every finding, most severe first, at most
/// [`MAX_ANNOTATIONS`].
pub fn annotations(report: &AnalysisReport) -> Vec<Annotation> {
    findings(report)
        .into_iter()
        .take(MAX_ANNOTATIONS)
        .map(Annotation::from_finding)
        .collect()
}

/// `::error file=...,line=...::message` lines for runs that cannot create a
/// check run (fork pull requests, read-only tokens). At most
/// [`WORKFLOW_COMMANDS_PER_LEVEL`] per level, most severe first; a final
/// notice counts the rest.
pub fn workflow_commands(report: &AnalysisReport) -> String {
    let mut out = String::new();
    let mut shown = [0usize; 3];
    let mut hidden = 0usize;
    for f in findings(report) {
        let (slot, command) = match f.severity {
            Severity::Failure => (0, "error"),
            Severity::Warning => (1, "warning"),
            Severity::Notice => (2, "notice"),
        };
        if shown[slot] == WORKFLOW_COMMANDS_PER_LEVEL {
            hidden += 1;
            continue;
        }
        shown[slot] += 1;
        let _ = writeln!(
            out,
            "::{command} file={},line={},endLine={},title={}::{}",
            escape_property(&f.path),
            f.start_line.max(1),
            f.end_line.max(f.start_line).max(1),
            escape_property(&format!("{} {}", f.rule.id(), f.rule.title())),
            escape_data(&f.message)
        );
    }
    if hidden > 0 {
        let _ = writeln!(
            out,
            "::notice title=Blastree::{}",
            escape_data(&format!(
                "{hidden} more finding(s) are not shown as annotations; see the job summary or the JSON report."
            ))
        );
    }
    out
}

/// Escapes a workflow command message.
pub fn escape_data(s: &str) -> String {
    s.replace('%', "%25")
        .replace('\r', "%0D")
        .replace('\n', "%0A")
}

/// Escapes a workflow command property value.
pub fn escape_property(s: &str) -> String {
    escape_data(s).replace(':', "%3A").replace(',', "%2C")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_workflow_commands() {
        assert_eq!(escape_data("50%\na"), "50%25%0Aa");
        assert_eq!(escape_property("a:b,c"), "a%3Ab%2Cc");
    }
}
