//! Call graph and blast radius for Blastree.
//!
//! Responsibilities (see `docs/SPEC.md` §5.6 and §7):
//!
//! - module resolution for TypeScript/JavaScript, Python and Go,
//! - building the `EdgeConfidence`-labelled call graph,
//! - ghost nodes and dangling references for removed symbols,
//! - reverse BFS from changed symbols with confidence propagation,
//! - entry point and test file detection,
//! - the deterministic risk score.
//!
//! This crate never touches the file system, the network or the environment.

mod graph;
mod index;
mod model;
mod radius;
mod resolve;
mod risk;

use std::collections::{BTreeMap, BTreeSet, HashMap};

use blastree_diff::{
    ChangeCategory, DiffResult, Evidence, EvidenceKind, SemanticChange, finalize_changes,
};

pub use graph::{CallGraph, build_graph};
pub use model::{
    BlastRadius, BlastRadiusItem, DanglingGroup, Edge, EdgeConfidence, EntryPointConfig,
    GraphError, GraphInput, GraphOptions, GraphResult, Location, RiskAssessment, RiskBand,
    RiskInputs, RiskTerm, RiskTermKind, SymbolKey,
};
pub use risk::risk_score;

/// Locations listed in one dangling-reference evidence entry.
const MAX_LISTED_LOCATIONS: usize = 5;

/// Builds the call graph, applies the call-graph rules to the diff's changes
/// (SPEC §7.4) and computes every seed's blast radius and the risk score.
pub fn analyze(
    input: &GraphInput<'_>,
    diff: &DiffResult,
    options: &GraphOptions,
) -> Result<GraphResult, GraphError> {
    let graph = build_graph(input, options)?;
    let mut changes = diff.changes.clone();
    upgrade_changes(&mut changes, &graph, input);
    limit_to_package_api(&mut changes, &graph);
    finalize_changes(&mut changes);

    let changed_tests: Vec<&str> = diff
        .files
        .iter()
        .flat_map(|f| std::iter::once(f.file_path.as_str()).chain(f.old_file_path.as_deref()))
        .filter(|p| graph.is_test_file(&SymbolKey::new(*p, blastree_ast::MODULE_SYMBOL)))
        .collect();

    let mut blast_radius = Vec::new();
    let mut seeds_tested = 0u32;
    let mut entry_points = BTreeSet::new();
    let mut callers: BTreeMap<SymbolKey, (u32, EdgeConfidence)> = BTreeMap::new();
    for change in &changes {
        if change.category < ChangeCategory::Behavioral {
            continue;
        }
        let head = head_key(change);
        let old = old_key(change);
        let Some(changed_symbol) = head.clone().or_else(|| old.clone()) else {
            continue;
        };
        let mut keys: Vec<SymbolKey> = head.into_iter().collect();
        if let Some(old) = old
            && !keys.contains(&old)
        {
            keys.push(old);
        }
        let starts: Vec<usize> = keys.iter().filter_map(|k| graph.node(k)).collect();
        let items = radius::reverse_bfs(&graph, &starts, options.max_depth);

        let tested = items.iter().any(|i| i.is_test_file)
            || changed_tests.iter().any(|t| {
                graph
                    .imports
                    .get(*t)
                    .is_some_and(|imported| keys.iter().any(|k| imported.contains(k)))
            });
        seeds_tested += u32::from(tested);
        let mut own_entry_point = None;
        for &s in &starts {
            if let Some(kind) = graph.nodes[s].entry_point {
                entry_points.insert(graph.nodes[s].key.clone());
                own_entry_point = own_entry_point.or(Some(kind));
            }
        }
        for item in &items {
            if item.entry_point.is_some() {
                entry_points.insert(item.symbol.clone());
            }
            if item.is_test_file {
                continue;
            }
            let slot = callers
                .entry(item.symbol.clone())
                .or_insert((item.hop_distance, item.confidence));
            slot.0 = slot.0.min(item.hop_distance);
            slot.1 = slot.1.max(item.confidence);
        }

        let mut dangling: Vec<Location> = keys
            .iter()
            .filter_map(|k| graph.dangling.get(k))
            .flatten()
            .cloned()
            .collect();
        dangling.sort();
        dangling.dedup();
        let (definite, possible) = items
            .into_iter()
            .partition(|i| i.confidence > EdgeConfidence::Heuristic);
        blast_radius.push(BlastRadius {
            change_id: change.id.clone(),
            changed_symbol,
            entry_point: own_entry_point,
            definite,
            possible,
            dangling_references: dangling,
        });
    }

    let count = |category| {
        u32::try_from(changes.iter().filter(|c| c.category == category).count()).unwrap_or(u32::MAX)
    };
    let mut inputs = RiskInputs {
        breaking_changes: count(ChangeCategory::BreakingApi),
        behavioral_changes: count(ChangeCategory::Behavioral),
        entry_points: u32::try_from(entry_points.len()).unwrap_or(u32::MAX),
        seeds: u32::try_from(blast_radius.len()).unwrap_or(u32::MAX),
        ..RiskInputs::default()
    };
    inputs.all_seeds_tested = inputs.seeds > 0 && seeds_tested == inputs.seeds;
    for (hop, confidence) in callers.values() {
        let slot = match (*hop == 1, *confidence > EdgeConfidence::Heuristic) {
            (true, true) => &mut inputs.direct_callers,
            (false, true) => &mut inputs.indirect_callers,
            (true, false) => &mut inputs.possible_direct_callers,
            (false, false) => &mut inputs.possible_indirect_callers,
        };
        *slot += 1;
    }

    Ok(GraphResult {
        changes,
        blast_radius,
        dangling: graph.dangling(),
        risk: risk_score(&inputs),
        unresolved_dynamic_calls: graph.unresolved_dynamic_calls,
        unresolved_imports: graph.unresolved_imports,
        warnings: graph.warnings.clone(),
    })
}

/// The change's symbol in head.
fn head_key(change: &SemanticChange) -> Option<SymbolKey> {
    change
        .symbol
        .as_deref()
        .map(|s| SymbolKey::new(change.file_path.as_str(), s))
}

/// The change's symbol in base.
fn old_key(change: &SemanticChange) -> Option<SymbolKey> {
    let symbol = change.old_symbol.as_deref().or(change.symbol.as_deref())?;
    let path = change.old_file_path.as_deref().unwrap_or(&change.file_path);
    Some(SymbolKey::new(path, symbol))
}

/// Note added to breaking evidence that was demoted.
const NOT_PACKAGE_API: &str = " (not part of the package API)";

/// `BreakingApi` from the diff means "exported from its module". Inside a
/// package, an internal module's exports are not API: nobody outside the
/// repository can import them, and head references would have made the
/// change dangling (SPEC §6.7, §7.6). Such changes keep their other
/// evidence; the breaking evidence becomes `Structural`.
fn limit_to_package_api(changes: &mut [SemanticChange], graph: &CallGraph) {
    for change in changes {
        if change.category != ChangeCategory::BreakingApi {
            continue;
        }
        let old = old_key(change);
        let head = head_key(change);
        if old.as_ref().is_some_and(|k| graph.dangling.contains_key(k))
            || is_package_api(graph, head.as_ref(), old.as_ref())
        {
            continue;
        }
        let mut category = ChangeCategory::Structural;
        for evidence in &mut change.evidence {
            if evidence.category == ChangeCategory::BreakingApi {
                evidence.category = ChangeCategory::Structural;
                evidence.detail.push_str(NOT_PACKAGE_API);
            }
            category = category.max(evidence.category);
        }
        change.category = category;
    }
}

/// Whether a symbol is part of a package's API, in head or in base.
///
/// - Symbols in test files never are.
/// - Python: a module with a `_name` path component (not `__init__`) is
///   private, unless a public package re-exports the symbol.
/// - TS/JS: inside a `package.json` package with a known entry, only what
///   the entry exposes. Outside one (an application, or no entry found),
///   every export counts, as before.
/// - Go: every exported name, except in `package main` and below an
///   `internal/` or `testdata/` directory.
fn is_package_api(graph: &CallGraph, head: Option<&SymbolKey>, old: Option<&SymbolKey>) -> bool {
    let keys: Vec<&SymbolKey> = head.into_iter().chain(old).collect();
    // Tests are never API, whatever their names look like.
    if keys.iter().any(|k| graph.is_test_path(&k.file_path)) {
        return false;
    }
    let exposed = |key: &SymbolKey| {
        let owner = key.qualified_name.split('.').next().unwrap_or_default();
        graph.public_api.contains(key)
            || graph
                .public_api
                .contains(&SymbolKey::new(key.file_path.as_str(), owner))
            || graph.public_files.contains(&key.file_path)
    };
    if keys.iter().any(|k| exposed(k)) {
        return true;
    }
    keys.iter().any(|key| {
        let path = key.file_path.as_str();
        if path.ends_with(".py") || path.ends_with(".pyi") {
            !is_private_python_module(path)
        } else if path.ends_with(".go") {
            !graph.go_private.contains(path)
        } else {
            !graph
                .package_roots
                .iter()
                .any(|root| root.is_empty() || path.starts_with(&format!("{root}/")))
        }
    })
}

/// `pkg/_utils.py`, `_internal/x.py`; not `pkg/__init__.py`.
fn is_private_python_module(path: &str) -> bool {
    let stem = path.rsplit_once('.').map_or(path, |(s, _)| s);
    stem.split('/')
        .any(|part| part.starts_with('_') && !(part.starts_with("__") && part.ends_with("__")))
}

/// A change whose base symbol head still references breaks those references:
/// `BreakingApi` when the symbol was exported, `Behavioral` otherwise
/// (SPEC §6.7, §7.4).
fn upgrade_changes(changes: &mut [SemanticChange], graph: &CallGraph, input: &GraphInput<'_>) {
    let exported: HashMap<(&str, &str), bool> = input
        .base
        .iter()
        .flat_map(|f| {
            f.definitions.iter().map(move |d| {
                (
                    (f.arena.file_path.as_str(), d.qualified_name.as_str()),
                    d.is_exported,
                )
            })
        })
        .collect();
    for change in changes {
        let Some(old) = old_key(change) else { continue };
        let Some(locations) = graph.dangling.get(&old) else {
            continue;
        };
        let was_exported = exported
            .get(&(old.file_path.as_str(), old.qualified_name.as_str()))
            .copied()
            .unwrap_or(change.is_exported);
        let category = if was_exported {
            ChangeCategory::BreakingApi
        } else {
            ChangeCategory::Behavioral
        };
        change.category = change.category.max(category);
        // Same-file references of deleted private symbols already have line
        // evidence from the diff.
        let has_line_evidence = change
            .evidence
            .iter()
            .any(|e| e.kind == EvidenceKind::DanglingReference);
        let listed: Vec<&Location> = locations
            .iter()
            .filter(|l| !has_line_evidence || l.file_path != old.file_path)
            .collect();
        if listed.is_empty() {
            continue;
        }
        let mut places: Vec<String> = listed
            .iter()
            .take(MAX_LISTED_LOCATIONS)
            .map(|l| format!("{}:{}", l.file_path, l.line))
            .collect();
        if listed.len() > MAX_LISTED_LOCATIONS {
            places.push(format!("and {} more", listed.len() - MAX_LISTED_LOCATIONS));
        }
        let name = old
            .qualified_name
            .rsplit('.')
            .next()
            .unwrap_or(&old.qualified_name);
        change.evidence.push(Evidence {
            kind: EvidenceKind::DanglingReference,
            category,
            old_line: None,
            new_line: None,
            detail: format!("`{name}` is still referenced from {}", places.join(", ")),
        });
    }
}
