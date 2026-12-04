//! Orchestration: file contents in memory to an [`AnalysisReport`]. Parsing
//! runs in parallel; results are collected in input order so the report does
//! not depend on scheduling.

use std::collections::{BTreeMap, BTreeSet};

use blastree_ast::{
    FileClass, NonAstReason, ParseError, ParseOptions, ParsedFile, PolicyOptions, classify_file,
    decode_source, is_default_excluded, language_for_path, parse_source,
};
use blastree_diff::{ChangeCategory, DiffOptions, FilePair, diff_files};
use blastree_git::Snapshot;
use blastree_graph::{GraphInput, GraphOptions, RiskInputs, analyze, risk_score};
use blastree_report::{
    AnalysisReport, CategoryCounts, NonAstFile, RevisionInfo, SCHEMA_VERSION, Stats, Warning,
};
use rayon::prelude::*;

/// Files with a larger share of tree-sitter error nodes are not analyzed.
const MAX_ERROR_PERCENT: u32 = 5;

/// Non-source files the call graph reads (module resolution, entry points).
const PROJECT_FILES: &[&str] = &["package.json", "tsconfig.json", "jsconfig.json"];

pub struct Settings {
    pub policy: PolicyOptions,
    pub parse: ParseOptions,
    pub diff: DiffOptions,
    pub graph: GraphOptions,
}

pub fn is_project_file(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    PROJECT_FILES.contains(&name)
}

/// Unchanged head files worth reading for the call graph.
pub fn wanted(path: &str, policy: &PolicyOptions) -> bool {
    if policy.default_excludes && is_default_excluded(path) {
        return false;
    }
    language_for_path(path).is_some() || is_project_file(path)
}

/// One changed file: paths and contents of both sides.
pub struct FileInput<'a> {
    /// `None` for an added file.
    pub old_path: Option<String>,
    /// `None` for a deleted file.
    pub new_path: Option<String>,
    pub old: Option<&'a [u8]>,
    pub new: Option<&'a [u8]>,
    pub old_excluded: bool,
    pub new_excluded: bool,
}

/// One side of a changed file after the file policy and parsing.
enum Side {
    Absent,
    Parsed(ParsedFile),
    NonAst(NonAstReason),
}

impl Side {
    fn parsed(&self) -> Option<&ParsedFile> {
        match self {
            Self::Parsed(p) => Some(p),
            _ => None,
        }
    }

    fn reason(&self) -> Option<NonAstReason> {
        match self {
            Self::NonAst(r) => Some(*r),
            _ => None,
        }
    }
}

struct ChangedFile {
    old_path: Option<String>,
    new_path: Option<String>,
    old: Side,
    new: Side,
    lines_added: u32,
    lines_deleted: u32,
    warnings: Vec<Warning>,
}

impl ChangedFile {
    /// Analyzed on the AST: no side was turned away by the file policy.
    fn analyzed(&self) -> bool {
        self.old.reason().is_none()
            && self.new.reason().is_none()
            && (self.old.parsed().is_some() || self.new.parsed().is_some())
    }

    fn non_ast(&self) -> Option<NonAstFile> {
        let reason = self.new.reason().or(self.old.reason())?;
        let path = self.new_path.clone().or(self.old_path.clone())?;
        let old_path = self
            .old_path
            .clone()
            .filter(|old| self.new_path.as_ref().is_some_and(|new| new != old));
        Some(NonAstFile {
            path,
            old_path,
            reason,
            lines_added: self.lines_added,
            lines_deleted: self.lines_deleted,
        })
    }
}

/// Applies the file policy to one side and parses it.
fn prepare(
    path: Option<&str>,
    contents: Option<&[u8]>,
    excluded: bool,
    settings: &Settings,
    warnings: &mut Vec<Warning>,
) -> Side {
    let (Some(path), Some(contents)) = (path, contents) else {
        return Side::Absent;
    };
    if excluded {
        return Side::NonAst(NonAstReason::Excluded);
    }
    let language = match classify_file(path, contents, &settings.policy) {
        FileClass::Supported(language) => language,
        FileClass::NonAst(reason) => return Side::NonAst(reason),
    };
    let Some(source) = decode_source(contents) else {
        return Side::NonAst(NonAstReason::NonUtf8);
    };
    match parse_source(path, language, source, &settings.parse) {
        Ok(parsed) if parsed.error_percent() > MAX_ERROR_PERCENT => {
            Side::NonAst(NonAstReason::ParseErrors)
        }
        Ok(parsed) => {
            let errors = parsed.arena.parse_errors.len();
            if errors > 0 {
                warnings.push(Warning {
                    file_path: Some(path.to_string()),
                    message: format!(
                        "{errors} syntax error{}; changes around {} may be reported imprecisely",
                        if errors == 1 { "" } else { "s" },
                        if errors == 1 { "it" } else { "them" }
                    ),
                });
            }
            Side::Parsed(parsed)
        }
        Err(ParseError::NodeLimit { .. } | ParseError::TooDeep { .. }) => {
            Side::NonAst(NonAstReason::NodeLimit)
        }
        Err(ParseError::Parser) => Side::NonAst(NonAstReason::ParseErrors),
    }
}

fn prepare_files(inputs: &[FileInput<'_>], settings: &Settings) -> Vec<ChangedFile> {
    inputs
        .par_iter()
        .map(|input| {
            let (lines_added, lines_deleted) = line_counts(input.old, input.new);
            let mut warnings = Vec::new();
            let old = prepare(
                input.old_path.as_deref(),
                input.old,
                input.old_excluded,
                settings,
                &mut Vec::new(),
            );
            let new = prepare(
                input.new_path.as_deref(),
                input.new,
                input.new_excluded,
                settings,
                &mut warnings,
            );
            ChangedFile {
                old_path: input.old_path.clone(),
                new_path: input.new_path.clone(),
                old,
                new,
                lines_added,
                lines_deleted,
                warnings,
            }
        })
        .collect()
}

/// Lines added and deleted, as `git diff` would count them; 0 for binaries.
pub fn line_counts(old: Option<&[u8]>, new: Option<&[u8]>) -> (u32, u32) {
    let is_binary = |c: &[u8]| c.iter().take(8000).any(|&b| b == 0);
    if old.is_some_and(is_binary) || new.is_some_and(is_binary) {
        return (0, 0);
    }
    let old = String::from_utf8_lossy(old.unwrap_or_default());
    let new = String::from_utf8_lossy(new.unwrap_or_default());
    let diff = similar::TextDiff::configure()
        .algorithm(similar::Algorithm::Myers)
        .diff_lines(old.as_ref(), new.as_ref());
    let (mut added, mut deleted) = (0u32, 0u32);
    for change in diff.iter_all_changes() {
        match change.tag() {
            similar::ChangeTag::Insert => added += 1,
            similar::ChangeTag::Delete => deleted += 1,
            similar::ChangeTag::Equal => {}
        }
    }
    (added, deleted)
}

/// Head files the pull request did not change, for the call graph.
struct Context {
    unchanged: Vec<ParsedFile>,
    project_files: BTreeMap<String, String>,
}

/// Runs the whole analysis on a git snapshot.
pub fn analyze_snapshot(
    snapshot: &Snapshot,
    settings: &Settings,
) -> Result<AnalysisReport, String> {
    let inputs: Vec<FileInput<'_>> = snapshot
        .changes
        .iter()
        .map(|change| {
            let old_path = change.base_path().map(String::from);
            let new_path = change.head_path().map(String::from);
            FileInput {
                old: content(&snapshot.base_contents, &old_path),
                new: content(&snapshot.head_contents, &new_path),
                old_excluded: old_path
                    .as_ref()
                    .is_some_and(|p| snapshot.excluded.contains(p)),
                new_excluded: new_path
                    .as_ref()
                    .is_some_and(|p| snapshot.excluded.contains(p)),
                old_path,
                new_path,
            }
        })
        .collect();

    let changed_head: BTreeSet<&str> = snapshot
        .changes
        .iter()
        .filter_map(|c| c.head_path())
        .collect();
    let project_files = snapshot
        .head_contents
        .iter()
        .filter(|(path, _)| is_project_file(path))
        .filter_map(|(path, bytes)| Some((path.clone(), decode_source(bytes)?.to_string())))
        .collect();
    let sources: Vec<(&String, &Vec<u8>)> = snapshot
        .head_contents
        .iter()
        .filter(|(path, _)| !changed_head.contains(path.as_str()) && !is_project_file(path))
        .collect();
    let unchanged: Vec<ParsedFile> = sources
        .par_iter()
        .map(|(path, bytes)| {
            match prepare(Some(path), Some(bytes), false, settings, &mut Vec::new()) {
                Side::Parsed(parsed) => Some(parsed),
                _ => None,
            }
        })
        .collect::<Vec<_>>()
        .into_iter()
        .flatten()
        .collect();

    build_report(
        &inputs,
        settings,
        Some(Context {
            unchanged,
            project_files,
        }),
        revision(&snapshot.base),
        revision(&snapshot.head),
    )
}

fn content<'a>(map: &'a BTreeMap<String, Vec<u8>>, path: &Option<String>) -> Option<&'a [u8]> {
    path.as_ref().and_then(|p| map.get(p).map(Vec::as_slice))
}

fn revision(r: &blastree_git::Revision) -> RevisionInfo {
    RevisionInfo {
        requested: r.requested.clone(),
        sha: r.sha.clone(),
    }
}

/// Compares two files directly: no call graph, risk from the changes only.
pub fn analyze_files(
    display_path: &str,
    old: (&str, &[u8]),
    new: (&str, &[u8]),
    settings: &Settings,
) -> Result<AnalysisReport, String> {
    let inputs = [FileInput {
        old_path: Some(display_path.to_string()),
        new_path: Some(display_path.to_string()),
        old: Some(old.1),
        new: Some(new.1),
        old_excluded: false,
        new_excluded: false,
    }];
    build_report(
        &inputs,
        settings,
        None,
        RevisionInfo {
            requested: old.0.to_string(),
            sha: None,
        },
        RevisionInfo {
            requested: new.0.to_string(),
            sha: None,
        },
    )
}

fn build_report(
    inputs: &[FileInput<'_>],
    settings: &Settings,
    context: Option<Context>,
    base: RevisionInfo,
    head: RevisionInfo,
) -> Result<AnalysisReport, String> {
    let files = prepare_files(inputs, settings);
    let analyzed: Vec<&ChangedFile> = files.iter().filter(|f| f.analyzed()).collect();
    let pairs: Vec<FilePair<'_>> = analyzed
        .iter()
        .map(|f| FilePair {
            old: f.old.parsed(),
            new: f.new.parsed(),
        })
        .collect();
    let diff = diff_files(&pairs, &settings.diff);

    let mut warnings: Vec<Warning> = analyzed
        .iter()
        .flat_map(|f| f.warnings.iter().cloned())
        .collect();
    let (changes, blast_radius, dangling, risk, dynamic, imports) = match &context {
        Some(context) => {
            let head: Vec<&ParsedFile> = files
                .iter()
                .filter_map(|f| f.new.parsed())
                .chain(&context.unchanged)
                .collect();
            let base: Vec<&ParsedFile> = files.iter().filter_map(|f| f.old.parsed()).collect();
            let input = GraphInput {
                head: &head,
                base: &base,
                project_files: &context.project_files,
            };
            let result = analyze(&input, &diff, &settings.graph).map_err(|e| e.to_string())?;
            warnings.extend(result.warnings.into_iter().map(|message| Warning {
                file_path: None,
                message,
            }));
            (
                result.changes,
                result.blast_radius,
                result.dangling,
                result.risk,
                result.unresolved_dynamic_calls,
                result.unresolved_imports,
            )
        }
        None => {
            let count = |category| {
                u32::try_from(
                    diff.changes
                        .iter()
                        .filter(|c| c.category == category)
                        .count(),
                )
                .unwrap_or(u32::MAX)
            };
            let risk = risk_score(&RiskInputs {
                breaking_changes: count(ChangeCategory::BreakingApi),
                behavioral_changes: count(ChangeCategory::Behavioral),
                ..RiskInputs::default()
            });
            (diff.changes.clone(), Vec::new(), Vec::new(), risk, 0, 0)
        }
    };
    warnings.sort_by(|a, b| (&a.file_path, &a.message).cmp(&(&b.file_path, &b.message)));
    warnings.dedup();

    let mut non_ast_files: Vec<NonAstFile> =
        files.iter().filter_map(ChangedFile::non_ast).collect();
    non_ast_files.sort_by(|a, b| a.path.cmp(&b.path));
    let to_u32 = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    let stats = Stats {
        files_changed: to_u32(files.len()),
        files_analyzed: to_u32(analyzed.len()),
        lines_added: files.iter().map(|f| f.lines_added).sum(),
        lines_deleted: files.iter().map(|f| f.lines_deleted).sum(),
        lines_cosmetic: diff.lines.cosmetic,
        lines_structural: diff.lines.structural,
        lines_semantic: diff.lines.semantic,
        noise_ratio_percent: u8::try_from(diff.lines.noise_ratio_percent()).unwrap_or(100),
        changes_by_category: CategoryCounts::of(&changes),
        unresolved_dynamic_calls: dynamic,
        unresolved_imports: imports,
    };
    Ok(AnalysisReport {
        schema_version: SCHEMA_VERSION,
        tool_version: env!("CARGO_PKG_VERSION").to_string(),
        base,
        head,
        stats,
        changes,
        blast_radius,
        dangling,
        risk,
        non_ast_files,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_lines_like_git() {
        assert_eq!(line_counts(Some(b"a\nb\n"), Some(b"a\nc\nd\n")), (2, 1));
        assert_eq!(line_counts(None, Some(b"x\ny\n")), (2, 0));
        assert_eq!(line_counts(Some(b"x\0y"), Some(b"z")), (0, 0));
    }

    #[test]
    fn wants_sources_and_project_files() {
        let policy = PolicyOptions::default();
        assert!(wanted("src/a.ts", &policy));
        assert!(wanted("package.json", &policy));
        assert!(wanted("web/tsconfig.json", &policy));
        assert!(!wanted("README.md", &policy));
        assert!(!wanted("node_modules/x/index.js", &policy));
    }
}
