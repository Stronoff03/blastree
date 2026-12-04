//! Parsing and canonical IR for Blastree.
//!
//! Responsibilities (see `docs/SPEC.tr.md` §4.2, §5.1–5.4 and §6.1–6.3):
//!
//! - file policy and language selection ([`classify_file`]),
//! - building the canonical IR ([`AstArena`]) from tree-sitter trees,
//! - equivalent-syntax canonicalization and Merkle hashing,
//! - extracting symbol definitions, references, signatures and entry point
//!   hints ([`parse_source`]).
//!
//! This crate never touches the file system, the network or the environment:
//! all input arrives in memory.

mod build;
mod canon;
mod hash;
pub mod lang;
mod parse;
mod policy;
mod symbols;
mod types;

pub use parse::{ParseError, ParseOptions, ParsedFile, parse_source};
pub use policy::{
    FileClass, NonAstReason, PolicyOptions, classify_file, decode_source, is_default_excluded,
    language_for_path,
};
pub use symbols::{
    EntryPointHint, EntryPointKind, ImportedName, MODULE_SYMBOL, Param, ParamKind, ReferenceKind,
    Signature, SymbolDef, SymbolReference,
};
pub use types::{
    AstArena, Hash32, IrNode, LanguageId, NodeId, SemanticRole, Span, Trivia, TriviaKind,
};
