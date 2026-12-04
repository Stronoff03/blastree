//! Git ingestion for Blastree.
//!
//! Responsibilities (see `docs/SPEC.tr.md` §3, §6.1 and §9.1):
//!
//! - computing the merge-base of the base and head revisions,
//! - listing changed files with rename detection,
//! - reading base/head contents and the full head tree into memory,
//! - the working-tree mode,
//! - applying the path-based part of the file policy.
//!
//! Git is driven through the `git` command line behind a `GitBackend` trait,
//! always with fixed, safe flags (`-z`, `core.quotepath=off`, `--no-ext-diff`,
//! `--no-textconv`).
