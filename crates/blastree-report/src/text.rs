//! Wording shared by the terminal and Markdown renderers.

use blastree_ast::{EntryPointKind, NonAstReason};
use blastree_diff::{ChangeCategory, EditAction, SemanticChange};
use blastree_graph::{BlastRadius, RiskBand};

use crate::model::{AnalysisReport, RevisionInfo};

pub(crate) fn band_label(band: RiskBand) -> &'static str {
    match band {
        RiskBand::Low => "Low risk",
        RiskBand::Medium => "Medium risk",
        RiskBand::High => "High risk",
    }
}

pub(crate) fn category_label(category: ChangeCategory) -> &'static str {
    match category {
        ChangeCategory::BreakingApi => "breaking",
        ChangeCategory::Behavioral => "behavioral",
        ChangeCategory::Structural => "structural",
        ChangeCategory::Cosmetic => "cosmetic",
    }
}

pub(crate) fn entry_point_label(kind: EntryPointKind) -> &'static str {
    match kind {
        EntryPointKind::HttpRoute => "HTTP route",
        EntryPointKind::Main => "main",
        EntryPointKind::ScheduledJob => "scheduled job",
        EntryPointKind::PublicPackageExport => "public API",
        EntryPointKind::Configured => "configured entry point",
    }
}

pub(crate) fn reason_label(reason: NonAstReason) -> &'static str {
    match reason {
        NonAstReason::UnsupportedLanguage => "unsupported language",
        NonAstReason::Excluded => "excluded",
        NonAstReason::TooLarge => "too large",
        NonAstReason::Binary => "binary",
        NonAstReason::NonUtf8 => "not UTF-8",
        NonAstReason::NodeLimit => "too many nodes",
        NonAstReason::ParseErrors => "parse errors",
    }
}

pub(crate) fn revision(r: &RevisionInfo) -> String {
    match &r.sha {
        Some(sha) => format!("{} ({})", r.requested, &sha[..sha.len().min(12)]),
        None if r.requested == "WORKING_TREE" => "working tree".to_string(),
        None => r.requested.clone(),
    }
}

/// `src/a.ts:12-20` (head lines; base lines for deletions).
pub(crate) fn location(change: &SemanticChange) -> String {
    match change.new_span.or(change.old_span) {
        Some(r) if r.start == r.end => format!("{}:{}", change.file_path, r.start),
        Some(r) => format!("{}:{}-{}", change.file_path, r.start, r.end),
        None => change.file_path.clone(),
    }
}

pub(crate) fn is_move(change: &SemanticChange) -> bool {
    matches!(
        change.action,
        EditAction::Moved | EditAction::CrossFileMoved
    )
}

/// "12 of 20 changed lines (60%) are cosmetic or structural".
pub(crate) fn noise_sentence(report: &AnalysisReport) -> String {
    let s = &report.stats;
    let total = s.lines_cosmetic + s.lines_structural + s.lines_semantic;
    if total == 0 {
        return "no changed lines in analyzed files".to_string();
    }
    format!(
        "{} of {} changed lines ({}%) are cosmetic or structural",
        s.lines_cosmetic + s.lines_structural,
        total,
        s.noise_ratio_percent
    )
}

pub(crate) fn counts_sentence(report: &AnalysisReport) -> String {
    let c = &report.stats.changes_by_category;
    format!(
        "{} breaking, {} behavioral, {} structural, {} cosmetic",
        c.breaking_api, c.behavioral, c.structural, c.cosmetic
    )
}

/// Entry points reached by a change (its own first), deduplicated, in item
/// order: `(qualified name, label)`.
pub(crate) fn entry_points(radius: &BlastRadius) -> Vec<(&str, &'static str)> {
    let mut out: Vec<(&str, &'static str)> = Vec::new();
    if let Some(kind) = radius.entry_point {
        out.push((
            radius.changed_symbol.qualified_name.as_str(),
            entry_point_label(kind),
        ));
    }
    for item in radius.definite.iter().chain(&radius.possible) {
        if let Some(kind) = item.entry_point {
            let entry = (item.symbol.qualified_name.as_str(), entry_point_label(kind));
            if !out.contains(&entry) {
                out.push(entry);
            }
        }
    }
    out
}

pub(crate) fn tests_count(radius: &BlastRadius) -> usize {
    radius
        .definite
        .iter()
        .chain(&radius.possible)
        .filter(|i| i.is_test_file)
        .count()
}

/// Percent-encodes a relative path for a URI reference (RFC 3986), keeping
/// `/` and unreserved characters.
pub(crate) fn uri_encode(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for byte in path.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                out.push(byte as char);
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// "1 file", "2 files".
pub(crate) fn plural(n: u32, noun: &str) -> String {
    if n == 1 {
        format!("{n} {noun}")
    } else {
        format!("{n} {noun}s")
    }
}

#[cfg(test)]
mod tests {
    use super::uri_encode;

    #[test]
    fn encodes_uris() {
        assert_eq!(uri_encode("src/a b/ç.ts"), "src/a%20b/%C3%A7.ts");
        assert_eq!(uri_encode("src/[id]/page.tsx"), "src/%5Bid%5D/page.tsx");
    }
}
