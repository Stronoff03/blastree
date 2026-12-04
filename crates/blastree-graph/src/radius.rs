//! Reverse BFS with confidence propagation (SPEC §7.5).

use std::{cmp::Ordering, collections::BTreeMap};

use crate::{
    graph::CallGraph,
    model::{BlastRadiusItem, EdgeConfidence},
};

/// Everything reachable from `starts` over incoming edges, at most
/// `max_depth` calls away. Each node keeps its first (smallest) hop; within a
/// hop the highest chain confidence wins, then the smallest call chain.
pub(crate) fn reverse_bfs(
    graph: &CallGraph,
    starts: &[usize],
    max_depth: u32,
) -> Vec<BlastRadiusItem> {
    let mut visited = vec![false; graph.nodes.len()];
    let mut frontier: Vec<(usize, EdgeConfidence, Vec<usize>)> = Vec::new();
    for &s in starts {
        if !visited[s] {
            visited[s] = true;
            frontier.push((s, EdgeConfidence::Exact, vec![s]));
        }
    }
    let mut items = Vec::new();
    for hop in 1..=max_depth {
        let mut best: BTreeMap<usize, (EdgeConfidence, Vec<usize>)> = BTreeMap::new();
        for (node, confidence, chain) in &frontier {
            for &(caller, edge) in &graph.incoming[*node] {
                if visited[caller] {
                    continue;
                }
                let candidate = ((*confidence).min(edge), {
                    let mut c = Vec::with_capacity(chain.len() + 1);
                    c.push(caller);
                    c.extend_from_slice(chain);
                    c
                });
                match best.get(&caller) {
                    Some(current) if better(graph, current, &candidate) != Ordering::Greater => {}
                    _ => {
                        best.insert(caller, candidate);
                    }
                }
            }
        }
        if best.is_empty() {
            break;
        }
        frontier.clear();
        for (node, (confidence, chain)) in best {
            visited[node] = true;
            let info = &graph.nodes[node];
            items.push(BlastRadiusItem {
                symbol: info.key.clone(),
                line: info.line,
                hop_distance: hop,
                confidence,
                entry_point: info.entry_point,
                is_test_file: info.is_test,
                call_chain: chain
                    .iter()
                    .map(|&n| graph.nodes[n].key.qualified_name.clone())
                    .collect(),
            });
            frontier.push((node, confidence, chain));
        }
    }
    items.sort_by(|a, b| (a.hop_distance, &a.symbol).cmp(&(b.hop_distance, &b.symbol)));
    items
}

/// `Greater` when `candidate` beats `current`.
fn better(
    graph: &CallGraph,
    current: &(EdgeConfidence, Vec<usize>),
    candidate: &(EdgeConfidence, Vec<usize>),
) -> Ordering {
    candidate.0.cmp(&current.0).then_with(|| {
        let keys = |c: &[usize]| c.iter().map(|&n| &graph.nodes[n].key).collect::<Vec<_>>();
        keys(&current.1).cmp(&keys(&candidate.1))
    })
}
