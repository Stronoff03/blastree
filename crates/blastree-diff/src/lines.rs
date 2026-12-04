//! Changed-line attribution for the noise ratio (SPEC §6.9).

use similar::{Algorithm, ChangeTag, TextDiff};

use crate::{
    aggregate::LineMarks,
    model::{FileLineStats, FilePair, LineRange, LineStats},
};

/// Level of every line of one side: 0 cosmetic, 1 structural, 2 semantic.
fn levels(source: &str, marks: &[(LineRange, u8)]) -> Vec<u8> {
    let count = source.lines().count() + 2;
    let mut levels = vec![0u8; count];
    for &(range, level) in marks {
        let end = (range.end as usize).min(count - 1);
        for slot in levels.iter_mut().take(end + 1).skip(range.start as usize) {
            *slot = (*slot).max(level);
        }
    }
    levels
}

pub(crate) fn attribute(pairs: &[FilePair<'_>], marks: &LineMarks) -> Vec<FileLineStats> {
    pairs
        .iter()
        .enumerate()
        .map(|(i, pair)| {
            let old = pair.old.map_or("", |f| &*f.arena.source);
            let new = pair.new.map_or("", |f| &*f.arena.source);
            let old_levels = levels(old, &marks.old[i]);
            let new_levels = levels(new, &marks.new[i]);
            let mut stats = LineStats::default();
            let diff = TextDiff::configure()
                .algorithm(Algorithm::Myers)
                .diff_lines(old, new);
            for change in diff.iter_all_changes() {
                let level = match change.tag() {
                    ChangeTag::Equal => continue,
                    ChangeTag::Delete => change.old_index().map(|l| old_levels[l + 1]),
                    ChangeTag::Insert => change.new_index().map(|l| new_levels[l + 1]),
                };
                match level.unwrap_or(0) {
                    2 => stats.semantic += 1,
                    1 => stats.structural += 1,
                    _ => stats.cosmetic += 1,
                }
            }
            let new_path = pair.new.map(|f| f.arena.file_path.clone());
            let old_path = pair.old.map(|f| f.arena.file_path.clone());
            let file_path = new_path.clone().or(old_path.clone()).unwrap_or_default();
            FileLineStats {
                old_file_path: old_path.filter(|p| *p != file_path),
                file_path,
                lines: stats,
            }
        })
        .collect()
}
