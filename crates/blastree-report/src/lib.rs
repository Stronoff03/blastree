//! Report rendering for Blastree.
//!
//! Responsibilities (see `docs/SPEC.tr.md` §5.7 and §10.4–10.7):
//!
//! - the terminal table,
//! - JSON output (`schema_version: 1`),
//! - the Markdown pull request comment,
//! - SARIF 2.1.0,
//! - GitHub Check Run annotation payloads.
//!
//! Rendering is plain `std::fmt` so output is deterministic and snapshot friendly.
//! This crate never touches the file system, the network or the environment.

mod annotations;
mod findings;
mod json;
mod markdown;
mod model;
mod sarif;
mod terminal;
mod text;

pub use annotations::{
    ANNOTATIONS_PER_REQUEST, Annotation, MAX_ANNOTATIONS, WORKFLOW_COMMANDS_PER_LEVEL, annotations,
    escape_data, escape_property, workflow_commands,
};
pub use findings::{Finding, Rule, Severity, example_chain, findings, impact_sentence};
pub use json::render_json;
pub use markdown::{MARKER, render_markdown};
pub use model::{
    AnalysisReport, CategoryCounts, NonAstFile, ReportOptions, RevisionInfo, SCHEMA_VERSION, Stats,
    Warning,
};
pub use sarif::render_sarif;
pub use terminal::render_terminal;
