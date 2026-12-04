//! Public graph, blast radius and risk data model (SPEC §5.6, §7.7).

use std::{collections::BTreeMap, fmt};

use blastree_ast::{EntryPointKind, ParsedFile};
use blastree_diff::SemanticChange;
use serde::{Deserialize, Serialize};

/// Ordered from low to high: `Heuristic < SameModule < Exact`. The
/// confidence of a chain is the minimum of its edges (the weakest link).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeConfidence {
    /// A call through an object of unknown type, or a name with several
    /// candidates.
    Heuristic,
    /// Resolved indirectly: barrel re-export, inheritance, alias fallback.
    SameModule,
    /// Same-file definition or a directly resolved explicit import.
    Exact,
}

impl EdgeConfidence {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Heuristic => "heuristic",
            Self::SameModule => "same_module",
            Self::Exact => "exact",
        }
    }
}

/// A node of the call graph: a definition or a file's `<module>`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SymbolKey {
    pub file_path: String,
    pub qualified_name: String,
}

impl SymbolKey {
    pub fn new(file_path: impl Into<String>, qualified_name: impl Into<String>) -> Self {
        Self {
            file_path: file_path.into(),
            qualified_name: qualified_name.into(),
        }
    }
}

impl fmt::Display for SymbolKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}::{}", self.file_path, self.qualified_name)
    }
}

/// One edge `from -> to`: `from` depends on `to`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Edge {
    pub from: SymbolKey,
    pub to: SymbolKey,
    pub confidence: EdgeConfidence,
}

/// A source position. `line` and `col` are 1-based.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Location {
    pub file_path: String,
    pub line: u32,
    pub col: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlastRadiusItem {
    pub symbol: SymbolKey,
    /// Definition line of the affected symbol (1 for `<module>`).
    pub line: u32,
    /// Calls between the affected and the changed symbol (>= 1).
    pub hop_distance: u32,
    /// Lowest edge confidence along the chain.
    pub confidence: EdgeConfidence,
    pub entry_point: Option<EntryPointKind>,
    pub is_test_file: bool,
    /// Qualified names from the affected symbol to the changed one, e.g.
    /// `["checkoutHandler", "applyPromo", "calculateTax"]`.
    pub call_chain: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlastRadius {
    pub change_id: String,
    pub changed_symbol: SymbolKey,
    /// Set when the changed symbol is itself an entry point.
    pub entry_point: Option<EntryPointKind>,
    /// `Exact` and `SameModule` chains.
    pub definite: Vec<BlastRadiusItem>,
    /// `Heuristic` chains.
    pub possible: Vec<BlastRadiusItem>,
    /// Head references that only resolve to the removed base symbol (§7.4).
    pub dangling_references: Vec<Location>,
}

/// Head references to a symbol that exists only in base.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DanglingGroup {
    /// The base symbol.
    pub symbol: SymbolKey,
    pub locations: Vec<Location>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskBand {
    Low,
    Medium,
    High,
}

impl RiskBand {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }

    /// 0–29 low, 30–69 medium, 70–100 high.
    pub fn of(score: u8) -> Self {
        match score {
            0..=29 => Self::Low,
            30..=69 => Self::Medium,
            _ => Self::High,
        }
    }
}

/// One line of the risk score breakdown (SPEC §7.7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskTermKind {
    /// +25 per `BreakingApi` change.
    BreakingChange,
    /// +8 per `Behavioral` change.
    BehavioralChange,
    /// +4 per definite caller at hop 1.
    DirectCaller,
    /// +2 per definite caller at hop >= 2.
    IndirectCaller,
    /// +2 per possible caller at hop 1.
    PossibleDirectCaller,
    /// +1 per possible caller at hop >= 2.
    PossibleIndirectCaller,
    /// +10 per affected or changed entry point.
    EntryPoint,
    /// `floor(raw * 85 / 100)` when every seed is covered by a test; `count`
    /// is the number of seeds.
    TestCoverage,
    /// The score is capped at 100.
    Cap,
}

impl RiskTermKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::BreakingChange => "breaking_change",
            Self::BehavioralChange => "behavioral_change",
            Self::DirectCaller => "direct_caller",
            Self::IndirectCaller => "indirect_caller",
            Self::PossibleDirectCaller => "possible_direct_caller",
            Self::PossibleIndirectCaller => "possible_indirect_caller",
            Self::EntryPoint => "entry_point",
            Self::TestCoverage => "test_coverage",
            Self::Cap => "cap",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RiskTerm {
    pub kind: RiskTermKind,
    pub count: u32,
    /// Points added (negative for the test coverage reduction and the cap).
    pub points: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RiskAssessment {
    /// 0–100.
    pub score: u8,
    pub band: RiskBand,
    pub breakdown: Vec<RiskTerm>,
}

/// Counts the risk score is computed from (SPEC §7.7).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RiskInputs {
    pub breaking_changes: u32,
    pub behavioral_changes: u32,
    pub direct_callers: u32,
    pub indirect_callers: u32,
    pub possible_direct_callers: u32,
    pub possible_indirect_callers: u32,
    pub entry_points: u32,
    pub seeds: u32,
    /// Every seed has a test file in its blast radius (or a changed test file
    /// imports it).
    pub all_seeds_tested: bool,
}

/// Configured entry points (`[entry_points]` in `.blastree.toml`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EntryPointConfig {
    /// Globs; the `<module>` and every export of a matching file.
    pub files: Vec<String>,
    /// Decorators such as `app.route`; the decorated definition.
    pub decorators: Vec<String>,
    /// Calls such as `app.get`; the handler passed as the last argument.
    pub call_patterns: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphOptions {
    /// Maximum BFS depth.
    pub max_depth: u32,
    /// Dynamic calls with more candidates get no edge.
    pub heuristic_candidate_limit: usize,
    /// Added to the built-in stoplist of common method names.
    pub stoplist_extra: Vec<String>,
    /// Test file globs; `None` uses the defaults of SPEC §7.6.
    pub test_patterns: Option<Vec<String>>,
    pub entry_points: EntryPointConfig,
    /// Path of the tsconfig in the project files; `None` tries
    /// `tsconfig.json`, then `jsconfig.json`.
    pub tsconfig: Option<String>,
    /// Python source roots; `None` uses `.` and, if any file is under it,
    /// `src`.
    pub python_source_roots: Option<Vec<String>>,
}

impl Default for GraphOptions {
    fn default() -> Self {
        Self {
            max_depth: 5,
            heuristic_candidate_limit: 5,
            stoplist_extra: Vec::new(),
            test_patterns: None,
            entry_points: EntryPointConfig::default(),
            tsconfig: None,
            python_source_roots: None,
        }
    }
}

/// Everything the call graph is built from, already in memory.
#[derive(Debug, Clone, Copy)]
pub struct GraphInput<'a> {
    /// Every supported source file of the head tree.
    pub head: &'a [&'a ParsedFile],
    /// Base versions of the files the pull request changed or deleted; used to
    /// find references to removed symbols.
    pub base: &'a [&'a ParsedFile],
    /// Non-source project files of the head tree by repository-relative path:
    /// `package.json`, `tsconfig.json`, `jsconfig.json`.
    pub project_files: &'a BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GraphResult {
    /// The diff changes after the upgrades of SPEC §7.4, re-sorted, with new
    /// ids.
    pub changes: Vec<SemanticChange>,
    /// One entry per seed change, in change order.
    pub blast_radius: Vec<BlastRadius>,
    /// Every symbol that head still references but that exists only in base.
    pub dangling: Vec<DanglingGroup>,
    pub risk: RiskAssessment,
    pub unresolved_dynamic_calls: u32,
    /// Relative imports that point at no file.
    pub unresolved_imports: u32,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GraphError {
    /// A test or entry point glob does not parse.
    InvalidPattern { pattern: String, message: String },
}

impl fmt::Display for GraphError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidPattern { pattern, message } => {
                write!(f, "invalid glob `{pattern}`: {message}")
            }
        }
    }
}

impl std::error::Error for GraphError {}
