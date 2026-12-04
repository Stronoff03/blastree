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
//! Git is driven through the `git` command line behind a [`GitBackend`]
//! trait, always with fixed, safe flags (`-z`, `core.quotepath=off`,
//! `--no-ext-diff`, `--no-textconv`).

mod cli;

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    path::Path,
};

use globset::{GlobBuilder, GlobSet, GlobSetBuilder};

pub use cli::GitCli;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitError {
    pub message: String,
}

impl GitError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for GitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for GitError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ChangeStatus {
    Added,
    Deleted,
    Modified,
    Renamed,
}

/// One changed file. Paths are repository-relative with `/` separators.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChange {
    pub status: ChangeStatus,
    /// Base path of a rename.
    pub old_path: Option<String>,
    /// Head path (base path for deletions).
    pub path: String,
}

impl FileChange {
    /// Path of the base side, if the file exists in base.
    pub fn base_path(&self) -> Option<&str> {
        match self.status {
            ChangeStatus::Added => None,
            ChangeStatus::Renamed => self.old_path.as_deref(),
            _ => Some(&self.path),
        }
    }

    /// Path of the head side, if the file exists in head.
    pub fn head_path(&self) -> Option<&str> {
        (self.status != ChangeStatus::Deleted).then_some(self.path.as_str())
    }
}

/// The git operations Blastree needs. `rev = None` means the working tree.
pub trait GitBackend {
    /// Absolute path of the repository's work tree.
    fn root(&self) -> &Path;
    /// Full SHA of a commit-ish.
    fn resolve_commit(&self, rev: &str) -> Result<String, GitError>;
    /// `origin/HEAD`'s branch, else `main`, else `master` (SPEC §9.1).
    fn default_base(&self) -> Result<String, GitError>;
    fn merge_base(&self, a: &str, b: &str) -> Result<String, GitError>;
    /// Files changed from `base` to `head` with rename detection, sorted by
    /// path. `head = None` compares with the working tree, untracked files
    /// that are not ignored included.
    fn changed_files(&self, base: &str, head: Option<&str>) -> Result<Vec<FileChange>, GitError>;
    /// Every regular file of a revision (or the working tree), sorted.
    fn list_files(&self, rev: Option<&str>) -> Result<Vec<String>, GitError>;
    /// Contents in the order of `paths`; `None` when a path cannot be read.
    fn read_files(
        &self,
        rev: Option<&str>,
        paths: &[String],
    ) -> Result<Vec<Option<Vec<u8>>>, GitError>;
    /// The subset of `paths` marked `linguist-generated` or
    /// `linguist-vendored` in `.gitattributes`.
    fn generated_paths(&self, rev: Option<&str>, paths: &[String])
    -> Result<Vec<String>, GitError>;
}

/// What to compare against the base.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeadSpec {
    Revision(String),
    WorkingTree,
}

pub struct IngestRequest<'a> {
    /// `None` picks the default base (SPEC §9.1).
    pub base: Option<&'a str>,
    pub head: HeadSpec,
    /// Configured exclude globs (`analysis.exclude`).
    pub exclude: &'a [String],
    /// Unchanged head files to read for the call graph (source files and
    /// project files such as `package.json`).
    pub wanted: &'a dyn Fn(&str) -> bool,
}

/// A requested revision and the commit it resolved to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Revision {
    pub requested: String,
    /// For the base, the merge-base commit; `None` for the working tree.
    pub sha: Option<String>,
}

/// Everything later stages need, in memory.
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub base: Revision,
    pub head: Revision,
    /// Sorted by path.
    pub changes: Vec<FileChange>,
    /// Base contents of changed files, by base path.
    pub base_contents: BTreeMap<String, Vec<u8>>,
    /// Head contents of changed files and of every wanted, not excluded,
    /// unchanged head file.
    pub head_contents: BTreeMap<String, Vec<u8>>,
    /// Paths excluded by configured globs or `.gitattributes`.
    pub excluded: BTreeSet<String>,
}

/// Builds a glob set from configured patterns.
pub fn glob_set(patterns: &[String]) -> Result<GlobSet, GitError> {
    let mut builder = GlobSetBuilder::new();
    for pattern in patterns {
        let glob = GlobBuilder::new(pattern)
            .literal_separator(true)
            .build()
            .map_err(|e| GitError::new(format!("invalid glob `{pattern}`: {}", e.kind())))?;
        builder.add(glob);
    }
    builder
        .build()
        .map_err(|e| GitError::new(format!("invalid glob set: {e}")))
}

/// Resolves the revisions and reads every file the analysis needs.
pub fn ingest(backend: &dyn GitBackend, request: &IngestRequest<'_>) -> Result<Snapshot, GitError> {
    let exclude = glob_set(request.exclude)?;
    let base_requested = match request.base {
        Some(base) => base.to_string(),
        None => backend.default_base()?,
    };
    let base_tip = backend.resolve_commit(&base_requested)?;
    let (head, head_rev) = match &request.head {
        HeadSpec::Revision(rev) => {
            let sha = backend.resolve_commit(rev)?;
            (
                Revision {
                    requested: rev.clone(),
                    sha: Some(sha.clone()),
                },
                Some(sha),
            )
        }
        HeadSpec::WorkingTree => (
            Revision {
                requested: "WORKING_TREE".to_string(),
                sha: None,
            },
            None,
        ),
    };
    let merge_base = {
        let head_commit = match &head_rev {
            Some(sha) => sha.clone(),
            None => backend.resolve_commit("HEAD")?,
        };
        backend.merge_base(&base_tip, &head_commit)?
    };
    let changes = backend.changed_files(&merge_base, head_rev.as_deref())?;

    let changed_head: BTreeSet<&str> = changes.iter().filter_map(FileChange::head_path).collect();
    let base_paths: Vec<String> = changes
        .iter()
        .filter_map(|c| c.base_path().map(String::from))
        .collect();
    let mut head_paths: Vec<String> = changed_head.iter().map(|p| p.to_string()).collect();
    let unchanged: Vec<String> = backend
        .list_files(head_rev.as_deref())?
        .into_iter()
        .filter(|p| !changed_head.contains(p.as_str()) && (request.wanted)(p))
        .collect();

    let mut excluded: BTreeSet<String> = base_paths
        .iter()
        .chain(&head_paths)
        .chain(&unchanged)
        .filter(|p| exclude.is_match(p.as_str()))
        .cloned()
        .collect();
    excluded.extend(backend.generated_paths(Some(&merge_base), &base_paths)?);
    let head_candidates: Vec<String> = head_paths.iter().chain(&unchanged).cloned().collect();
    excluded.extend(backend.generated_paths(head_rev.as_deref(), &head_candidates)?);

    // Changed files are always read (their line counts are reported even
    // when excluded); unchanged ones only when they are not excluded.
    head_paths.extend(unchanged.into_iter().filter(|p| !excluded.contains(p)));
    let base_contents = read_map(backend, Some(&merge_base), base_paths)?;
    let head_contents = read_map(backend, head_rev.as_deref(), head_paths)?;

    Ok(Snapshot {
        base: Revision {
            requested: base_requested,
            sha: Some(merge_base),
        },
        head,
        changes,
        base_contents,
        head_contents,
        excluded,
    })
}

fn read_map(
    backend: &dyn GitBackend,
    rev: Option<&str>,
    paths: Vec<String>,
) -> Result<BTreeMap<String, Vec<u8>>, GitError> {
    let contents = backend.read_files(rev, &paths)?;
    Ok(paths
        .into_iter()
        .zip(contents)
        .filter_map(|(p, c)| c.map(|c| (p, c)))
        .collect())
}
