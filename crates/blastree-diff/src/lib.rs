//! Semantic diff engine for Blastree.
//!
//! Responsibilities (see `docs/SPEC.md` §5.5 and §6.4–6.9):
//!
//! - four-phase tree matching (in-file top-down, PR-wide exact moves,
//!   in-file bottom-up with recovery, PR-wide similarity moves),
//! - deriving node-level edit actions,
//! - aggregating actions into symbol-level `SemanticChange`s,
//! - classifying changes and checking signature compatibility,
//! - attributing changed lines for the noise ratio.
//!
//! This crate never touches the file system, the network or the environment.

mod actions;
mod aggregate;
mod global;
mod go;
mod grammar;
mod lines;
mod matcher;
mod model;
mod rust;
mod signature;
mod tree;

pub use model::{
    ChangeCategory, DiffOptions, DiffResult, EditAction, Evidence, EvidenceKind, FileLineStats,
    FilePair, LineRange, LineStats, SemanticChange,
};

use matcher::Matcher;
use tree::{FileView, Mapping, Sides};

/// Compares the base and head versions of every file of a pull request.
///
/// The result is deterministic: it depends only on the inputs and their
/// order, never on hash map iteration or timing.
pub fn diff_files(pairs: &[FilePair<'_>], options: &DiffOptions) -> DiffResult {
    let index = |i: usize| u32::try_from(i).expect("too many files");
    let sides = Sides {
        old: pairs
            .iter()
            .enumerate()
            .map(|(i, p)| p.old.map(|f| FileView::new(index(i), f)))
            .collect(),
        new: pairs
            .iter()
            .enumerate()
            .map(|(i, p)| p.new.map(|f| FileView::new(index(i), f)))
            .collect(),
    };
    let mut map = Mapping::new(&sides);
    let both = |i: usize| sides.old[i].as_ref().zip(sides.new[i].as_ref());

    // Phase A: in-file top-down.
    for i in 0..pairs.len() {
        if let Some((old, new)) = both(i) {
            let mut m = Matcher {
                old,
                new,
                map: &mut map,
                options,
            };
            m.top_down(old.arena.root, new.arena.root);
        }
    }
    // Phase B: PR-wide exact moves, before bottom-up can steal them.
    global::exact_moves(&sides, &mut map, options);
    // Phase C: in-file bottom-up with recovery.
    for i in 0..pairs.len() {
        if let Some((old, new)) = both(i) {
            let mut m = Matcher {
                old,
                new,
                map: &mut map,
                options,
            };
            m.bottom_up(old.arena.root, new.arena.root);
        }
    }
    // Phase D: PR-wide similarity moves.
    global::similar_moves(&sides, &mut map, options);

    let actions = actions::derive(&sides, &map);
    let (mut changes, marks) = aggregate::aggregate(&sides, &map, &actions, options);
    finalize_changes(&mut changes);
    let files = lines::attribute(pairs, &marks);
    let mut total = LineStats::default();
    for f in &files {
        total.add(&f.lines);
    }
    DiffResult {
        changes,
        files,
        lines: total,
    }
}

/// Sorts changes by (path, line, symbol) and assigns stable ids (SPEC §6.6).
///
/// The id depends on the category, so later stages that change a category
/// (the call graph upgrades of SPEC §7.4) call this again.
pub fn finalize_changes(changes: &mut [SemanticChange]) {
    let line = |c: &SemanticChange| c.new_span.or(c.old_span).map_or(0, |r| r.start);
    changes.sort_by(|a, b| {
        (
            &a.file_path,
            line(a),
            a.display_symbol(),
            a.action,
            &a.old_file_path,
        )
            .cmp(&(
                &b.file_path,
                line(b),
                b.display_symbol(),
                b.action,
                &b.old_file_path,
            ))
    });
    let mut seen: std::collections::HashMap<String, u32> = std::collections::HashMap::new();
    for change in changes.iter_mut() {
        let key = [
            change.category.as_str(),
            change.action.as_str(),
            change.old_file_path.as_deref().unwrap_or(""),
            &change.file_path,
            change.old_symbol.as_deref().unwrap_or(""),
            change.symbol.as_deref().unwrap_or(""),
        ]
        .join("\u{1f}");
        let ordinal = seen.entry(key.clone()).or_insert(0);
        let input = format!("{key}\u{1f}{ordinal}");
        *ordinal += 1;
        change.id = blake3::hash(input.as_bytes()).to_hex()[..16].to_string();
    }
}
