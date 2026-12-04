//! Public diff data model (SPEC §5.5).

use blastree_ast::{ParsedFile, SemanticRole};
use serde::{Deserialize, Serialize};

/// Ordered from low to high; a change's category is the maximum of all the
/// rules that apply to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeCategory {
    /// Comments, formatting, equivalent spellings, import order, docstrings.
    Cosmetic,
    /// Moves, local renames, type-only changes of private code.
    Structural,
    /// Conditions, loops, calls, literals, return/throw flow, new code.
    Behavioral,
    /// A change that breaks the public API (SPEC §6.7, §6.8).
    BreakingApi,
}

impl ChangeCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cosmetic => "cosmetic",
            Self::Structural => "structural",
            Self::Behavioral => "behavioral",
            Self::BreakingApi => "breaking_api",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EditAction {
    Inserted,
    Deleted,
    Updated,
    Renamed,
    Moved,
    MovedAndUpdated,
    CrossFileMoved,
    CrossFileMovedAndUpdated,
}

impl EditAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Inserted => "inserted",
            Self::Deleted => "deleted",
            Self::Updated => "updated",
            Self::Renamed => "renamed",
            Self::Moved => "moved",
            Self::MovedAndUpdated => "moved_and_updated",
            Self::CrossFileMoved => "cross_file_moved",
            Self::CrossFileMovedAndUpdated => "cross_file_moved_and_updated",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceKind {
    ConditionChanged,
    OperatorChanged,
    CallChanged,
    LiteralChanged,
    ReturnOrThrowChanged,
    /// Any other changed expression.
    ExpressionChanged,
    StatementInserted,
    StatementDeleted,
    /// A statement changed its position (reordered or moved into a new block).
    StatementMoved,
    SignatureChanged,
    ExportRemoved,
    /// An export list or re-export changed without removing an export.
    ExportChanged,
    /// An import declaration was added, removed, changed or reordered.
    ImportChanged,
    LocalRename,
    TypeAnnotationChanged,
    DanglingReference,
}

impl EvidenceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ConditionChanged => "condition_changed",
            Self::OperatorChanged => "operator_changed",
            Self::CallChanged => "call_changed",
            Self::LiteralChanged => "literal_changed",
            Self::ReturnOrThrowChanged => "return_or_throw_changed",
            Self::ExpressionChanged => "expression_changed",
            Self::StatementInserted => "statement_inserted",
            Self::StatementDeleted => "statement_deleted",
            Self::StatementMoved => "statement_moved",
            Self::SignatureChanged => "signature_changed",
            Self::ExportRemoved => "export_removed",
            Self::ExportChanged => "export_changed",
            Self::ImportChanged => "import_changed",
            Self::LocalRename => "local_rename",
            Self::TypeAnnotationChanged => "type_annotation_changed",
            Self::DanglingReference => "dangling_reference",
        }
    }
}

/// One concrete reason behind a change, anchored to the changed lines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Evidence {
    pub kind: EvidenceKind,
    /// The category this evidence contributes to its change.
    pub category: ChangeCategory,
    pub old_line: Option<u32>,
    pub new_line: Option<u32>,
    /// E.g. "`>` -> `>=`".
    pub detail: String,
}

/// Inclusive 1-based line range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineRange {
    pub start: u32,
    pub end: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SemanticChange {
    /// Stable fingerprint (SPEC §6.6).
    pub id: String,
    /// Head path (base path for deletions).
    pub file_path: String,
    /// Base path when it differs: file renames and cross-file moves.
    pub old_file_path: Option<String>,
    /// Qualified name in head; `None` for deletions.
    pub symbol: Option<String>,
    /// Qualified name in base, when it differs or the symbol was deleted.
    pub old_symbol: Option<String>,
    pub role: SemanticRole,
    pub action: EditAction,
    pub category: ChangeCategory,
    pub is_exported: bool,
    pub old_span: Option<LineRange>,
    pub new_span: Option<LineRange>,
    /// At most `DiffOptions::max_evidence` entries.
    pub evidence: Vec<Evidence>,
    /// Number of evidence entries left out.
    pub evidence_truncated: u32,
    pub summary: String,
}

impl SemanticChange {
    /// Qualified name in head, or in base for deletions.
    pub fn display_symbol(&self) -> &str {
        self.symbol
            .as_deref()
            .or(self.old_symbol.as_deref())
            .unwrap_or_default()
    }
}

/// Changed-line attribution (SPEC §6.9).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineStats {
    pub semantic: u32,
    pub structural: u32,
    pub cosmetic: u32,
}

impl LineStats {
    pub fn total(&self) -> u32 {
        self.semantic + self.structural + self.cosmetic
    }

    /// `floor(100 * (cosmetic + structural) / total)`, 0 when nothing changed.
    pub fn noise_ratio_percent(&self) -> u32 {
        let total = u64::from(self.total());
        if total == 0 {
            return 0;
        }
        let noise = u64::from(self.cosmetic) + u64::from(self.structural);
        u32::try_from(noise * 100 / total).unwrap_or(100)
    }

    pub(crate) fn add(&mut self, other: &LineStats) {
        self.semantic += other.semantic;
        self.structural += other.structural;
        self.cosmetic += other.cosmetic;
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileLineStats {
    /// Head path (base path for deleted files).
    pub file_path: String,
    pub old_file_path: Option<String>,
    pub lines: LineStats,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffResult {
    /// Sorted by (path, line, symbol, id).
    pub changes: Vec<SemanticChange>,
    /// In input order.
    pub files: Vec<FileLineStats>,
    pub lines: LineStats,
}

/// Tunable thresholds (SPEC §6.4). Percentages keep the arithmetic integral.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffOptions {
    /// Minimum height for top-down matching.
    pub min_height: u32,
    /// Minimum Dice similarity for bottom-up matching.
    pub dice_min_percent: u32,
    /// Minimum Dice similarity for matching definitions with different names.
    pub rename_dice_min_percent: u32,
    /// Minimum bag similarity for a PR-wide move of a uniquely named definition.
    pub bag_same_name_min_percent: u32,
    /// Minimum bag similarity for any other PR-wide move.
    pub bag_min_percent: u32,
    /// Maximum evidence entries kept per change.
    pub max_evidence: usize,
}

impl Default for DiffOptions {
    fn default() -> Self {
        Self {
            min_height: 2,
            dice_min_percent: 50,
            rename_dice_min_percent: 75,
            bag_same_name_min_percent: 30,
            bag_min_percent: 75,
            max_evidence: 20,
        }
    }
}

/// One file of the pull request: base and head versions. A git rename is one
/// pair; an added file has no `old`, a deleted file no `new`.
#[derive(Debug, Clone, Copy)]
pub struct FilePair<'a> {
    pub old: Option<&'a ParsedFile>,
    pub new: Option<&'a ParsedFile>,
}
