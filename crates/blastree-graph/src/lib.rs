//! Call graph and blast radius for Blastree.
//!
//! Responsibilities (see `docs/SPEC.tr.md` §5.6 and §7):
//!
//! - module resolution for TypeScript/JavaScript and Python,
//! - building the `EdgeConfidence`-labelled call graph,
//! - ghost nodes and dangling references for removed symbols,
//! - reverse BFS from changed symbols with confidence propagation,
//! - entry point and test file detection,
//! - the deterministic risk score.
//!
//! This crate never touches the file system, the network or the environment.
