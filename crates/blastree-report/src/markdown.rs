//! The Markdown pull request comment (SPEC §10.4).

use std::fmt::Write as _;

use blastree_diff::{ChangeCategory, SemanticChange};

use crate::{
    findings::example_chain,
    model::{AnalysisReport, ReportOptions},
    text::{
        band_label, category_label, counts_sentence, entry_points, is_move, noise_sentence, plural,
        reason_label, revision, tests_count, uri_encode,
    },
};

/// First line of every comment; the GitHub integration finds its own comment
/// by it.
pub const MARKER: &str = "<!-- blastree:report -->";

/// Rows of the "Review first" table; the rest are only counted.
const MAX_REVIEW_ROWS: usize = 50;

const TRUNCATED_NOTE: &str = "_Some details were left out to keep this comment under the size limit. The JSON report has everything._\n";

/// Sections dropped, in this order, while the comment is too long.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Drop {
    None,
    Cosmetic,
    Structural,
    PossibleCallers,
}

pub fn render_markdown(report: &AnalysisReport, options: &ReportOptions) -> String {
    for drop in [
        Drop::None,
        Drop::Cosmetic,
        Drop::Structural,
        Drop::PossibleCallers,
    ] {
        let out = render(report, options, drop);
        if out.chars().count() <= options.max_comment_chars {
            return out;
        }
    }
    // Still too long: cut at a line boundary.
    let full = render(report, options, Drop::PossibleCallers);
    let budget = options
        .max_comment_chars
        .saturating_sub(TRUNCATED_NOTE.chars().count() + 1);
    let mut out = String::new();
    for line in full.split_inclusive('\n') {
        if out.chars().count() + line.chars().count() > budget {
            break;
        }
        out.push_str(line);
    }
    out.push('\n');
    out.push_str(TRUNCATED_NOTE);
    out
}

fn render(report: &AnalysisReport, options: &ReportOptions, drop: Drop) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "{MARKER}");
    let _ = writeln!(
        out,
        "## Blastree: {}/100 — {}\n",
        report.risk.score,
        band_label(report.risk.band)
    );
    let _ = writeln!(
        out,
        "`{}` → `{}` · {} changed, {} analyzed on the AST · +{} −{} lines\n",
        revision(&report.base),
        revision(&report.head),
        plural(report.stats.files_changed, "file"),
        report.stats.files_analyzed,
        report.stats.lines_added,
        report.stats.lines_deleted
    );
    let _ = writeln!(out, "- **Noise:** {}.", noise_sentence(report));
    let _ = writeln!(out, "- **Changes:** {}.", counts_sentence(report));
    if report.stats.unresolved_dynamic_calls + report.stats.unresolved_imports > 0 {
        let _ = writeln!(
            out,
            "- **Unresolved:** {} dynamic calls, {} imports.",
            report.stats.unresolved_dynamic_calls, report.stats.unresolved_imports
        );
    }

    review_first(&mut out, report, options);
    blast_radius(&mut out, report);
    dangling(&mut out, report, options);
    details(&mut out, report, options, drop);
    if drop > Drop::None {
        let _ = write!(out, "\n{TRUNCATED_NOTE}");
    }
    out
}

fn review_first(out: &mut String, report: &AnalysisReport, options: &ReportOptions) {
    let mut changes: Vec<&SemanticChange> = report
        .changes
        .iter()
        .filter(|c| c.category >= ChangeCategory::Behavioral)
        .collect();
    if changes.is_empty() {
        return;
    }
    // Breaking first, then by number of definite callers; the stable sort
    // keeps the report order otherwise.
    changes.sort_by_key(|c| {
        let callers = report.radius_of(c).map_or(0, |r| r.definite.len());
        (std::cmp::Reverse(c.category), std::cmp::Reverse(callers))
    });
    let _ = writeln!(out, "\n### Review first\n");
    let _ = writeln!(out, "| Category | Change | Location | Callers |");
    let _ = writeln!(out, "| :--- | :--- | :--- | :--- |");
    for change in changes.iter().take(MAX_REVIEW_ROWS) {
        let callers = report.radius_of(change).map_or_else(
            || "—".to_string(),
            |r| {
                format!(
                    "{} definite, {} possible",
                    r.definite.len(),
                    r.possible.len()
                )
            },
        );
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} |",
            category_label(change.category),
            cell(&change.summary),
            change_link(change, options),
            callers
        );
    }
    if changes.len() > MAX_REVIEW_ROWS {
        let _ = writeln!(
            out,
            "\n_…and {} more; see the JSON report._",
            changes.len() - MAX_REVIEW_ROWS
        );
    }
}

fn blast_radius(out: &mut String, report: &AnalysisReport) {
    if report.blast_radius.is_empty() {
        return;
    }
    let _ = writeln!(out, "\n### Blast radius\n");
    let _ = writeln!(
        out,
        "| Changed symbol | Definite | Possible | Entry points | Tests | Example chain |"
    );
    let _ = writeln!(out, "| :--- | ---: | ---: | :--- | ---: | :--- |");
    for radius in &report.blast_radius {
        let entries = entry_points(radius);
        let chain = example_chain(radius)
            .map_or_else(|| "—".to_string(), |i| code(&i.call_chain.join(" ← ")));
        let _ = writeln!(
            out,
            "| `{}` | {} | {} | {} | {} | {} |",
            cell(&radius.changed_symbol.to_string()),
            radius.definite.len(),
            radius.possible.len(),
            if entries.is_empty() {
                "—".to_string()
            } else {
                entries
                    .iter()
                    .map(|(name, label)| format!("{} ({label})", code(name)))
                    .collect::<Vec<_>>()
                    .join(", ")
            },
            tests_count(radius),
            chain
        );
    }
}

fn dangling(out: &mut String, report: &AnalysisReport, options: &ReportOptions) {
    if report.dangling.is_empty() {
        return;
    }
    let _ = writeln!(out, "\n### Dangling references\n");
    for group in &report.dangling {
        for l in &group.locations {
            let _ = writeln!(
                out,
                "- {} still uses `{}` from `{}`",
                link(&l.file_path, l.line, l.line, options),
                group.symbol.qualified_name,
                group.symbol.file_path
            );
        }
    }
}

fn details(out: &mut String, report: &AnalysisReport, options: &ReportOptions, drop: Drop) {
    // Risk breakdown: small, always kept.
    if !report.risk.breakdown.is_empty() {
        open(out, "Risk score breakdown");
        let _ = writeln!(out, "| Term | Count | Points |");
        let _ = writeln!(out, "| :--- | ---: | ---: |");
        for term in &report.risk.breakdown {
            let _ = writeln!(
                out,
                "| {} | {} | {:+} |",
                term.kind.as_str(),
                term.count,
                term.points
            );
        }
        close(out);
    }

    if drop < Drop::Structural {
        let moves: Vec<_> = report
            .changes
            .iter()
            .filter(|c| c.category == ChangeCategory::Structural && is_move(c))
            .collect();
        if !moves.is_empty() {
            open(out, &format!("Moves ({})", moves.len()));
            for change in moves {
                let _ = writeln!(out, "- {} {}", change_link(change, options), change.summary);
            }
            close(out);
        }
        let structural: Vec<_> = report
            .changes
            .iter()
            .filter(|c| c.category == ChangeCategory::Structural && !is_move(c))
            .collect();
        if !structural.is_empty() {
            open(out, &format!("Structural changes ({})", structural.len()));
            for change in structural {
                let _ = writeln!(out, "- {} {}", change_link(change, options), change.summary);
            }
            close(out);
        }
    }

    let cosmetic: Vec<_> = report
        .changes
        .iter()
        .filter(|c| c.category == ChangeCategory::Cosmetic)
        .collect();
    if !cosmetic.is_empty() && drop < Drop::Cosmetic {
        open(out, &format!("Cosmetic changes ({})", cosmetic.len()));
        if options.show_cosmetic {
            for change in cosmetic {
                let _ = writeln!(out, "- {} {}", change_link(change, options), change.summary);
            }
        } else {
            let _ = writeln!(
                out,
                "{} lines changed only in formatting, comments or equivalent spellings. Set `report.show_cosmetic = true` to list them.",
                report.stats.lines_cosmetic
            );
        }
        close(out);
    }

    if drop < Drop::PossibleCallers {
        let possible: usize = report.blast_radius.iter().map(|r| r.possible.len()).sum();
        if possible > 0 {
            open(out, &format!("Possible callers ({possible})"));
            for radius in report
                .blast_radius
                .iter()
                .filter(|r| !r.possible.is_empty())
            {
                let _ = writeln!(out, "- `{}`", radius.changed_symbol);
                for item in &radius.possible {
                    let _ = writeln!(
                        out,
                        "  - {} `{}` (hop {}): {}",
                        link(&item.symbol.file_path, item.line, item.line, options),
                        item.symbol.qualified_name,
                        item.hop_distance,
                        code(&item.call_chain.join(" ← "))
                    );
                }
            }
            close(out);
        }
    }

    if !report.non_ast_files.is_empty() {
        open(
            out,
            &format!("Not analyzed on the AST ({})", report.non_ast_files.len()),
        );
        let _ = writeln!(out, "| File | Reason | Added | Deleted |");
        let _ = writeln!(out, "| :--- | :--- | ---: | ---: |");
        for f in &report.non_ast_files {
            let _ = writeln!(
                out,
                "| `{}` | {} | {} | {} |",
                cell(&f.path),
                reason_label(f.reason),
                f.lines_added,
                f.lines_deleted
            );
        }
        close(out);
    }

    if !report.warnings.is_empty() {
        open(out, &format!("Warnings ({})", report.warnings.len()));
        for w in &report.warnings {
            match &w.file_path {
                Some(path) => {
                    let _ = writeln!(out, "- `{path}`: {}", w.message);
                }
                None => {
                    let _ = writeln!(out, "- {}", w.message);
                }
            }
        }
        close(out);
    }
}

fn open(out: &mut String, summary: &str) {
    let _ = writeln!(out, "\n<details><summary>{summary}</summary>\n");
}

fn close(out: &mut String) {
    let _ = writeln!(out, "\n</details>");
}

/// A link to the head lines of a change; plain text for deletions.
fn change_link(change: &SemanticChange, options: &ReportOptions) -> String {
    match change.new_span {
        Some(r) => link(&change.file_path, r.start, r.end, options),
        None => format!("`{}` (deleted)", cell(&change.file_path)),
    }
}

fn link(path: &str, start: u32, end: u32, options: &ReportOptions) -> String {
    let label = if start == end {
        format!("{path}:{start}")
    } else {
        format!("{path}:{start}-{end}")
    };
    match &options.link_base {
        Some(base) => {
            let anchor = if start == end {
                format!("#L{start}")
            } else {
                format!("#L{start}-L{end}")
            };
            format!("[`{}`]({base}{}{anchor})", cell(&label), uri_encode(path))
        }
        None => format!("`{}`", cell(&label)),
    }
}

/// Inline code, safe in a table cell; keeps names such as `<module>` from
/// being read as HTML.
fn code(s: &str) -> String {
    format!("`{}`", cell(&s.replace('`', "'")))
}

/// Keeps a value inside one table cell.
fn cell(s: &str) -> String {
    s.replace('|', "\\|").replace(['\n', '\r'], " ")
}

#[cfg(test)]
mod tests {
    use blastree_ast::SemanticRole;
    use blastree_diff::{EditAction, LineRange};
    use blastree_graph::{RiskAssessment, RiskBand};

    use super::*;
    use crate::model::{CategoryCounts, RevisionInfo, SCHEMA_VERSION, Stats};

    fn change(i: u32, category: ChangeCategory) -> SemanticChange {
        SemanticChange {
            id: format!("{i:016x}"),
            file_path: format!("src/file{i}.ts"),
            old_file_path: None,
            symbol: Some(format!("f{i}")),
            old_symbol: None,
            role: SemanticRole::FunctionDef,
            action: EditAction::Updated,
            category,
            is_exported: false,
            old_span: Some(LineRange { start: 1, end: 3 }),
            new_span: Some(LineRange { start: 1, end: 3 }),
            evidence: Vec::new(),
            evidence_truncated: 0,
            summary: format!("Changed function `f{i}`"),
        }
    }

    fn report(changes: Vec<SemanticChange>) -> AnalysisReport {
        AnalysisReport {
            schema_version: SCHEMA_VERSION,
            tool_version: "0.0.0".to_string(),
            base: RevisionInfo {
                requested: "main".to_string(),
                sha: Some("0".repeat(40)),
            },
            head: RevisionInfo {
                requested: "WORKING_TREE".to_string(),
                sha: None,
            },
            stats: Stats {
                changes_by_category: CategoryCounts::of(&changes),
                ..Stats::default()
            },
            changes,
            blast_radius: Vec::new(),
            dangling: Vec::new(),
            risk: RiskAssessment {
                score: 0,
                band: RiskBand::Low,
                breakdown: Vec::new(),
            },
            non_ast_files: Vec::new(),
            warnings: Vec::new(),
        }
    }

    #[test]
    fn drops_structural_details_before_review_items() {
        let mut changes: Vec<_> = (0..200)
            .map(|i| change(i, ChangeCategory::Structural))
            .collect();
        changes.push(change(999, ChangeCategory::Behavioral));
        let report = report(changes);
        let full = render_markdown(&report, &ReportOptions::default());
        assert!(full.contains("Structural changes (200)"));
        assert!(!full.contains(TRUNCATED_NOTE));

        let options = ReportOptions {
            max_comment_chars: 2_000,
            ..ReportOptions::default()
        };
        let short = render_markdown(&report, &options);
        assert!(short.chars().count() <= 2_000);
        assert!(short.starts_with(MARKER));
        assert!(short.contains("Changed function `f999`"));
        assert!(!short.contains("Structural changes"));
        assert!(short.contains(TRUNCATED_NOTE));
    }

    #[test]
    fn hard_cut_stays_under_the_limit() {
        let changes = (0..40)
            .map(|i| change(i, ChangeCategory::Behavioral))
            .collect();
        let options = ReportOptions {
            max_comment_chars: 600,
            ..ReportOptions::default()
        };
        let out = render_markdown(&report(changes), &options);
        assert!(out.chars().count() <= 600, "{}", out.chars().count());
        assert!(out.ends_with(TRUNCATED_NOTE));
    }

    #[test]
    fn links_use_the_link_base() {
        let options = ReportOptions {
            link_base: Some("https://example.invalid/blob/abc/".to_string()),
            ..ReportOptions::default()
        };
        let out = render_markdown(
            &report(vec![change(1, ChangeCategory::Behavioral)]),
            &options,
        );
        assert!(
            out.contains(
                "[`src/file1.ts:1-3`](https://example.invalid/blob/abc/src/file1.ts#L1-L3)"
            ),
            "{out}"
        );
        assert!(out.contains("`main (000000000000)` → `working tree`"));
        assert!(
            out.contains("· 0 files changed, 0 analyzed on the AST ·"),
            "{out}"
        );
    }
}
