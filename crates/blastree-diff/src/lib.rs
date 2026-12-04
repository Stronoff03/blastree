//! Semantic diff engine for Blastree.
//!
//! Responsibilities (see `docs/SPEC.tr.md` §5.5 and §6.4–6.9):
//!
//! - four-phase tree matching (in-file top-down, PR-wide exact moves,
//!   in-file bottom-up with recovery, PR-wide similarity moves),
//! - deriving node-level edit actions,
//! - aggregating actions into symbol-level `SemanticChange`s,
//! - classifying changes and checking signature compatibility,
//! - attributing changed lines for the noise ratio.
//!
//! This crate never touches the file system, the network or the environment.
