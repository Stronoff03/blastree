//! Git snapshot to [`blastree_engine`] inputs. The analysis itself lives in
//! the engine, shared with the WebAssembly build.

use std::collections::{BTreeMap, BTreeSet};

use blastree_ast::decode_source;
use blastree_engine::{Context, FileInput, Settings, analyze, is_project_file, parse_unchanged};
use blastree_git::Snapshot;
use blastree_report::{AnalysisReport, RevisionInfo};

/// Runs the whole analysis on a git snapshot.
pub fn analyze_snapshot(
    snapshot: &Snapshot,
    settings: &Settings,
) -> Result<AnalysisReport, String> {
    let inputs: Vec<FileInput<'_>> = snapshot
        .changes
        .iter()
        .map(|change| {
            let old_path = change.base_path().map(String::from);
            let new_path = change.head_path().map(String::from);
            FileInput {
                old: content(&snapshot.base_contents, &old_path),
                new: content(&snapshot.head_contents, &new_path),
                old_excluded: old_path
                    .as_ref()
                    .is_some_and(|p| snapshot.excluded.contains(p)),
                new_excluded: new_path
                    .as_ref()
                    .is_some_and(|p| snapshot.excluded.contains(p)),
                old_path,
                new_path,
                line_counts: None,
            }
        })
        .collect();

    let changed_head: BTreeSet<&str> = snapshot
        .changes
        .iter()
        .filter_map(|c| c.head_path())
        .collect();
    let project_files = snapshot
        .head_contents
        .iter()
        .filter(|(path, _)| is_project_file(path))
        .filter_map(|(path, bytes)| Some((path.clone(), decode_source(bytes)?.to_string())))
        .collect();
    let sources: Vec<(&str, &[u8])> = snapshot
        .head_contents
        .iter()
        .filter(|(path, _)| !changed_head.contains(path.as_str()) && !is_project_file(path))
        .map(|(path, bytes)| (path.as_str(), bytes.as_slice()))
        .collect();
    let unchanged = parse_unchanged(&sources, settings);

    analyze(
        &inputs,
        settings,
        Some(Context {
            unchanged,
            project_files,
        }),
        revision(&snapshot.base),
        revision(&snapshot.head),
    )
}

fn content<'a>(map: &'a BTreeMap<String, Vec<u8>>, path: &Option<String>) -> Option<&'a [u8]> {
    path.as_ref().and_then(|p| map.get(p).map(Vec::as_slice))
}

fn revision(r: &blastree_git::Revision) -> RevisionInfo {
    RevisionInfo {
        requested: r.requested.clone(),
        sha: r.sha.clone(),
    }
}
