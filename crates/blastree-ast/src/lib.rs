//! Parsing and canonical IR for Blastree.
//!
//! Responsibilities (see `docs/SPEC.tr.md` §4.2, §5.1–5.4 and §6.1–6.3):
//!
//! - file policy and language selection,
//! - building the canonical IR (`AstArena`) from tree-sitter trees,
//! - equivalent-syntax canonicalization and Merkle hashing,
//! - extracting symbol definitions, references and signatures.
//!
//! This crate never touches the file system, the network or the environment:
//! all input arrives in memory.
