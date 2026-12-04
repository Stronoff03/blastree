//! Report rendering for Blastree.
//!
//! Responsibilities (see `docs/SPEC.tr.md` §5.7 and §10.4–10.7):
//!
//! - the terminal table,
//! - JSON output (`schema_version: 1`),
//! - the Markdown pull request comment,
//! - SARIF 2.1.0,
//! - GitHub Check Run annotation payloads.
//!
//! Rendering is plain `std::fmt` so output is deterministic and snapshot friendly.
//! This crate never touches the file system, the network or the environment.
