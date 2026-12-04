//! The top-level report model, JSON schema version 1 (SPEC §5.7).

use blastree_ast::NonAstReason;
use blastree_diff::{ChangeCategory, SemanticChange};
use blastree_graph::{BlastRadius, DanglingGroup, RiskAssessment};
use serde::{Deserialize, Serialize};

/// Incremented on every backward-incompatible change of the JSON output.
pub const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnalysisReport {
    pub schema_version: u32,
    pub tool_version: String,
    pub base: RevisionInfo,
    pub head: RevisionInfo,
    pub stats: Stats,
    /// Sorted by (path, line, symbol).
    pub changes: Vec<SemanticChange>,
    /// One entry per `Behavioral`/`BreakingApi` change.
    pub blast_radius: Vec<BlastRadius>,
    /// Every symbol head still references but that exists only in base.
    pub dangling: Vec<DanglingGroup>,
    pub risk: RiskAssessment,
    /// Changed files reported as line counts only, sorted by path.
    pub non_ast_files: Vec<NonAstFile>,
    pub warnings: Vec<Warning>,
}

impl AnalysisReport {
    /// The blast radius of a change.
    pub fn radius_of(&self, change: &SemanticChange) -> Option<&BlastRadius> {
        self.blast_radius.iter().find(|b| b.change_id == change.id)
    }

    pub fn has_breaking(&self) -> bool {
        self.changes
            .iter()
            .any(|c| c.category == ChangeCategory::BreakingApi)
    }
}

/// `{ requested: "main", sha: "<merge-base sha>" }`; the working tree has no
/// SHA.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevisionInfo {
    pub requested: String,
    pub sha: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CategoryCounts {
    pub breaking_api: u32,
    pub behavioral: u32,
    pub structural: u32,
    pub cosmetic: u32,
}

impl CategoryCounts {
    pub fn of(changes: &[SemanticChange]) -> Self {
        let mut counts = Self::default();
        for change in changes {
            let slot = match change.category {
                ChangeCategory::BreakingApi => &mut counts.breaking_api,
                ChangeCategory::Behavioral => &mut counts.behavioral,
                ChangeCategory::Structural => &mut counts.structural,
                ChangeCategory::Cosmetic => &mut counts.cosmetic,
            };
            *slot += 1;
        }
        counts
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stats {
    pub files_changed: u32,
    /// Changed files analyzed on the AST.
    pub files_analyzed: u32,
    pub lines_added: u32,
    pub lines_deleted: u32,
    /// Changed lines of AST-analyzed files, by attribution (SPEC §6.9).
    pub lines_cosmetic: u32,
    pub lines_structural: u32,
    pub lines_semantic: u32,
    /// `floor(100 * (cosmetic + structural) / (cosmetic + structural + semantic))`.
    pub noise_ratio_percent: u8,
    pub changes_by_category: CategoryCounts,
    pub unresolved_dynamic_calls: u32,
    pub unresolved_imports: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NonAstFile {
    /// Head path (base path for deletions).
    pub path: String,
    /// Base path of a rename.
    pub old_path: Option<String>,
    pub reason: NonAstReason,
    pub lines_added: u32,
    pub lines_deleted: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Warning {
    pub file_path: Option<String>,
    pub message: String,
}

/// Options shared by the renderers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportOptions {
    /// List cosmetic changes one by one instead of only counting them.
    pub show_cosmetic: bool,
    /// Markdown size limit; sections are dropped to stay under it.
    pub max_comment_chars: usize,
    /// Prefix for source links, e.g.
    /// `https://github.com/owner/repo/blob/<head sha>/`; plain locations when
    /// `None`.
    pub link_base: Option<String>,
}

impl Default for ReportOptions {
    fn default() -> Self {
        Self {
            show_cosmetic: false,
            max_comment_chars: 60_000,
            link_base: None,
        }
    }
}
