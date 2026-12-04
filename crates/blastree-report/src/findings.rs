//! Changes mapped to located findings: the single table behind check run
//! annotations and SARIF results (SPEC §10.5).

use std::collections::BTreeMap;

use blastree_ast::EntryPointKind;
use blastree_diff::{ChangeCategory, SemanticChange};
use blastree_graph::{BlastRadius, BlastRadiusItem, EdgeConfidence, Location, SymbolKey};

use crate::model::AnalysisReport;

/// Definite callers from which a behavior change counts as high impact.
const HIGH_IMPACT_CALLERS: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Rule {
    /// `BLAST001`
    BreakingApi,
    /// `BLAST002`
    DanglingReference,
    /// `BLAST003`
    HighImpactBehavior,
    /// `BLAST004`
    BehaviorChange,
}

impl Rule {
    pub const ALL: [Rule; 4] = [
        Rule::BreakingApi,
        Rule::DanglingReference,
        Rule::HighImpactBehavior,
        Rule::BehaviorChange,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::BreakingApi => "BLAST001",
            Self::DanglingReference => "BLAST002",
            Self::HighImpactBehavior => "BLAST003",
            Self::BehaviorChange => "BLAST004",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::BreakingApi => "breaking-api",
            Self::DanglingReference => "dangling-reference",
            Self::HighImpactBehavior => "high-impact-behavior",
            Self::BehaviorChange => "behavior-change",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::BreakingApi => "Breaking API change",
            Self::DanglingReference => "Dangling reference",
            Self::HighImpactBehavior => "High-impact behavior change",
            Self::BehaviorChange => "Behavior change",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::BreakingApi => {
                "An exported symbol was removed, renamed, unexported or changed incompatibly."
            }
            Self::DanglingReference => {
                "This reference still uses a symbol that the change removed, renamed, moved or unexported."
            }
            Self::HighImpactBehavior => {
                "Behavior changed in a symbol with three or more definite callers or that reaches an entry point."
            }
            Self::BehaviorChange => {
                "Behavior changed: a condition, call, literal, operator or statement."
            }
        }
    }

    pub fn severity(self) -> Severity {
        match self {
            Self::BreakingApi | Self::DanglingReference => Severity::Failure,
            Self::HighImpactBehavior => Severity::Warning,
            Self::BehaviorChange => Severity::Notice,
        }
    }
}

/// Check run annotation level; SARIF `error`/`warning`/`note`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    Failure,
    Warning,
    Notice,
}

impl Severity {
    pub fn sarif_level(self) -> &'static str {
        match self {
            Self::Failure => "error",
            Self::Warning => "warning",
            Self::Notice => "note",
        }
    }

    pub fn annotation_level(self) -> &'static str {
        match self {
            Self::Failure => "failure",
            Self::Warning => "warning",
            Self::Notice => "notice",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub rule: Rule,
    pub severity: Severity,
    /// Head path.
    pub path: String,
    pub start_line: u32,
    pub end_line: u32,
    pub message: String,
    /// Stable across commits: no line numbers.
    pub fingerprint: String,
    pub category: Option<ChangeCategory>,
    pub action: Option<&'static str>,
    pub symbol: String,
}

/// Every finding, most severe first, then by path and line.
pub fn findings(report: &AnalysisReport) -> Vec<Finding> {
    let mut out = Vec::new();
    for change in &report.changes {
        if let Some(finding) = change_finding(change, report.radius_of(change)) {
            out.push(finding);
        }
    }

    // Which change owns each dangling location.
    let mut owner: BTreeMap<&Location, &str> = BTreeMap::new();
    for radius in &report.blast_radius {
        for location in &radius.dangling_references {
            owner.entry(location).or_insert(&radius.change_id);
        }
    }
    for group in &report.dangling {
        let mut per_file: BTreeMap<&str, u32> = BTreeMap::new();
        for location in &group.locations {
            let ordinal = per_file.entry(&location.file_path).or_insert(0);
            let id = owner
                .get(location)
                .map_or_else(|| group.symbol.to_string(), |id| id.to_string());
            out.push(Finding {
                rule: Rule::DanglingReference,
                severity: Rule::DanglingReference.severity(),
                path: location.file_path.clone(),
                start_line: location.line,
                end_line: location.line,
                message: dangling_message(&group.symbol),
                fingerprint: format!("{id}:{}:{ordinal}", location.file_path),
                category: None,
                action: None,
                symbol: group.symbol.qualified_name.clone(),
            });
            *ordinal += 1;
        }
    }
    out.sort_by(|a, b| {
        (a.severity, &a.path, a.start_line, a.rule, &a.fingerprint).cmp(&(
            b.severity,
            &b.path,
            b.start_line,
            b.rule,
            &b.fingerprint,
        ))
    });
    out
}

fn dangling_message(symbol: &SymbolKey) -> String {
    let name = short_name(&symbol.qualified_name);
    format!(
        "`{name}` is still used here, but `{}` no longer provides it.",
        symbol.file_path
    )
}

fn short_name(qualified: &str) -> &str {
    qualified.rsplit('.').next().unwrap_or(qualified)
}

fn change_finding(change: &SemanticChange, radius: Option<&BlastRadius>) -> Option<Finding> {
    let rule = match change.category {
        ChangeCategory::BreakingApi => Rule::BreakingApi,
        ChangeCategory::Behavioral if radius.is_some_and(is_high_impact) => {
            Rule::HighImpactBehavior
        }
        ChangeCategory::Behavioral => Rule::BehaviorChange,
        _ => return None,
    };
    // Only changes with a head location get a finding.
    change.symbol.as_ref()?;
    let span = change.new_span?;
    let (start_line, end_line) = change
        .evidence
        .iter()
        .find_map(|e| e.new_line)
        .map_or((span.start, span.end), |l| (l, l));

    let mut message = change.summary.clone();
    let breaking: Vec<&str> = change
        .evidence
        .iter()
        .filter(|e| e.category == ChangeCategory::BreakingApi)
        .map(|e| e.detail.as_str())
        .collect();
    if !breaking.is_empty() {
        message.push_str(": ");
        message.push_str(&breaking.join("; "));
    }
    message.push('.');
    if let Some(radius) = radius {
        message.push(' ');
        message.push_str(&impact_sentence(radius));
    }
    Some(Finding {
        rule,
        severity: rule.severity(),
        path: change.file_path.clone(),
        start_line,
        end_line,
        message,
        fingerprint: change.id.clone(),
        category: Some(change.category),
        action: Some(change.action.as_str()),
        symbol: change.display_symbol().to_string(),
    })
}

fn is_high_impact(radius: &BlastRadius) -> bool {
    radius.definite.len() >= HIGH_IMPACT_CALLERS
        || radius.entry_point.is_some()
        || radius
            .definite
            .iter()
            .chain(&radius.possible)
            .any(|i| i.entry_point.is_some())
}

/// "Affects 3 definite and 1 possible callers, e.g. a <- b <- c."
pub fn impact_sentence(radius: &BlastRadius) -> String {
    let (definite, possible) = (radius.definite.len(), radius.possible.len());
    if definite + possible == 0 {
        return "No callers found in the repository.".to_string();
    }
    let mut out = format!(
        "Affects {definite} definite and {possible} possible caller{}",
        if definite + possible == 1 { "" } else { "s" }
    );
    if let Some(item) = example_chain(radius) {
        out.push_str(", e.g. ");
        out.push_str(&item.call_chain.join(" <- "));
    }
    out.push('.');
    out
}

/// The chain worth showing: one that reaches a route, `main` or job, else
/// any entry point, else the deepest definite one, else the first possible
/// one.
pub fn example_chain(radius: &BlastRadius) -> Option<&BlastRadiusItem> {
    let all = || radius.definite.iter().chain(&radius.possible);
    all()
        .find(|i| {
            i.entry_point
                .is_some_and(|k| k != EntryPointKind::PublicPackageExport)
        })
        .or_else(|| all().find(|i| i.entry_point.is_some()))
        .or_else(|| {
            radius
                .definite
                .iter()
                .filter(|i| i.confidence > EdgeConfidence::Heuristic)
                .max_by(|a, b| {
                    a.hop_distance
                        .cmp(&b.hop_distance)
                        .then_with(|| b.symbol.cmp(&a.symbol))
                })
        })
        .or_else(|| radius.possible.first())
}
