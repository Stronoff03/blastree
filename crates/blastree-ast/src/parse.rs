//! Public entry point: source text to IR, definitions and references.

use std::fmt;

use crate::{
    build::build_arena,
    lang::adapter_for,
    symbols::{EntryPointHint, SymbolDef, SymbolReference},
    types::{AstArena, LanguageId},
};

/// Size limits for one file (SPEC §6.1). There is deliberately no time limit:
/// it would make output depend on the machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseOptions {
    pub max_nodes: usize,
    /// Maximum tree depth; deeper (machine-generated) code is rejected so that
    /// recursive passes cannot overflow the stack.
    pub max_depth: usize,
}

impl Default for ParseOptions {
    fn default() -> Self {
        Self {
            max_nodes: 50_000,
            max_depth: 1_500,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseError {
    NodeLimit {
        limit: usize,
    },
    TooDeep {
        limit: usize,
    },
    /// Tree-sitter refused the grammar or the input.
    Parser,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NodeLimit { limit } => write!(f, "file has more than {limit} IR nodes"),
            Self::TooDeep { limit } => write!(f, "file is nested deeper than {limit} levels"),
            Self::Parser => f.write_str("tree-sitter failed to parse the file"),
        }
    }
}

impl std::error::Error for ParseError {}

/// A parsed file with everything extracted from it.
#[derive(Debug, Clone)]
pub struct ParsedFile {
    pub arena: AstArena,
    /// In source order.
    pub definitions: Vec<SymbolDef>,
    /// In source order.
    pub references: Vec<SymbolReference>,
    pub entry_points: Vec<EntryPointHint>,
}

impl ParsedFile {
    /// Share of the IR covered by tree-sitter error nodes, in percent.
    pub fn error_percent(&self) -> u32 {
        if self.arena.is_empty() {
            return 0;
        }
        let errors = self.arena.parse_errors.len();
        u32::try_from(errors * 100 / self.arena.len()).unwrap_or(100)
    }
}

/// Parses `source` (already decoded, without BOM) as `language`.
/// `file_path` must be repository-relative with `/` separators.
pub fn parse_source(
    file_path: &str,
    language: LanguageId,
    source: &str,
    options: &ParseOptions,
) -> Result<ParsedFile, ParseError> {
    let adapter = adapter_for(language);
    let arena = build_arena(adapter, file_path, source, options)?;
    let definitions = adapter.extract_definitions(&arena);
    let references = adapter.extract_references(&arena, &definitions);
    let entry_points = adapter.entry_point_hints(&arena, &definitions);
    Ok(ParsedFile {
        arena,
        definitions,
        references,
        entry_points,
    })
}
