//! Plain-text output for the terminal. No colors, so the output is the same
//! everywhere and can be snapshot tested.

use std::fmt::Write as _;

use blastree_diff::ChangeCategory;

use crate::{
    findings::impact_sentence,
    model::{AnalysisReport, ReportOptions},
    text::{
        band_label, category_label, counts_sentence, entry_points, location, noise_sentence,
        plural, reason_label, revision, tests_count,
    },
};

pub fn render_terminal(report: &AnalysisReport, options: &ReportOptions) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "Blastree {}: {} -> {}",
        report.tool_version,
        revision(&report.base),
        revision(&report.head)
    );
    let _ = writeln!(
        out,
        "Risk {}/100 ({}); {}",
        report.risk.score,
        band_label(report.risk.band),
        noise_sentence(report)
    );
    let _ = writeln!(
        out,
        "{} changed, {} analyzed on the AST, +{} -{} lines; changes: {}",
        plural(report.stats.files_changed, "file"),
        report.stats.files_analyzed,
        report.stats.lines_added,
        report.stats.lines_deleted,
        counts_sentence(report)
    );

    for category in [
        ChangeCategory::BreakingApi,
        ChangeCategory::Behavioral,
        ChangeCategory::Structural,
        ChangeCategory::Cosmetic,
    ] {
        let changes: Vec<_> = report
            .changes
            .iter()
            .filter(|c| c.category == category)
            .collect();
        if changes.is_empty() {
            continue;
        }
        let _ = writeln!(
            out,
            "\n{} changes ({})",
            capitalize(category_label(category)),
            changes.len()
        );
        if category == ChangeCategory::Cosmetic && !options.show_cosmetic {
            let _ = writeln!(out, "  (hidden; enable report.show_cosmetic to list them)");
            continue;
        }
        for change in changes {
            let _ = writeln!(out, "  {}  {}", location(change), change.summary);
            if category >= ChangeCategory::Behavioral {
                for e in &change.evidence {
                    let line = e.new_line.or(e.old_line);
                    let _ = writeln!(
                        out,
                        "    - {}{}: {}",
                        e.kind.as_str(),
                        line.map_or(String::new(), |l| format!(" (L{l})")),
                        e.detail
                    );
                }
                if change.evidence_truncated > 0 {
                    let _ = writeln!(out, "    - ... {} more", change.evidence_truncated);
                }
            }
        }
    }

    if !report.blast_radius.is_empty() {
        let _ = writeln!(out, "\nBlast radius");
        for radius in &report.blast_radius {
            let _ = writeln!(
                out,
                "  {}  {}",
                radius.changed_symbol,
                impact_sentence(radius)
            );
            let entries = entry_points(radius);
            if !entries.is_empty() {
                let list: Vec<String> = entries
                    .iter()
                    .map(|(name, label)| format!("{name} ({label})"))
                    .collect();
                let _ = writeln!(out, "    entry points: {}", list.join(", "));
            }
            let tests = tests_count(radius);
            if tests > 0 {
                let _ = writeln!(out, "    tests: {tests}");
            }
            for item in radius.definite.iter().chain(&radius.possible) {
                let _ = writeln!(
                    out,
                    "    hop {}  {}  {}:{}  [{}]{}",
                    item.hop_distance,
                    item.symbol.qualified_name,
                    item.symbol.file_path,
                    item.line,
                    item.confidence.as_str(),
                    if item.is_test_file { " test" } else { "" }
                );
            }
        }
    }

    if !report.dangling.is_empty() {
        let _ = writeln!(out, "\nDangling references");
        for group in &report.dangling {
            for l in &group.locations {
                let _ = writeln!(
                    out,
                    "  {}:{}:{}  uses `{}` from {}",
                    l.file_path, l.line, l.col, group.symbol.qualified_name, group.symbol.file_path
                );
            }
        }
    }

    if !report.risk.breakdown.is_empty() {
        let _ = writeln!(out, "\nRisk score");
        for term in &report.risk.breakdown {
            let _ = writeln!(
                out,
                "  {:<26} x{:<3} {:+}",
                term.kind.as_str(),
                term.count,
                term.points
            );
        }
    }

    if !report.non_ast_files.is_empty() {
        let _ = writeln!(out, "\nNot analyzed on the AST");
        for f in &report.non_ast_files {
            let _ = writeln!(
                out,
                "  {}  {}  +{} -{}",
                f.path,
                reason_label(f.reason),
                f.lines_added,
                f.lines_deleted
            );
        }
    }

    if !report.warnings.is_empty() {
        let _ = writeln!(out, "\nWarnings");
        for w in &report.warnings {
            match &w.file_path {
                Some(path) => {
                    let _ = writeln!(out, "  {path}: {}", w.message);
                }
                None => {
                    let _ = writeln!(out, "  {}", w.message);
                }
            }
        }
    }
    out
}

fn capitalize(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}
