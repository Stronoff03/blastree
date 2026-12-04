//! Node-level edit actions derived from the mapping (SPEC §6.5).

use blastree_ast::NodeId;

use crate::{
    aggregate::wrapped_definitions,
    tree::{FileView, Loc, Mapping, Sides},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NodeAction {
    /// Root of an unmatched region of the base tree.
    Deleted(Loc),
    /// Root of an unmatched region of the head tree.
    Inserted(Loc),
    /// A matched leaf whose label (or token) changed.
    Updated(Loc, Loc),
    /// A matched node whose parent changed or whose sibling order changed.
    Moved(Loc, Loc),
}

/// An unmatched node starts a region if its parent is matched, is the file
/// root, or if the node is a definition (definitions are separate units).
/// File roots themselves never start a region.
fn starts_region(view: &FileView<'_>, id: NodeId, matched: impl Fn(NodeId) -> bool) -> bool {
    match view.parent(id) {
        None => false,
        Some(p) => matched(p) || p == view.arena.root || view.def_at.contains_key(&id),
    }
}

/// The first ancestor of a definition node that is not one of its wrappers.
fn anchor(view: &FileView<'_>, def_node: NodeId) -> Option<NodeId> {
    let mut parent = view.parent(def_node)?;
    while parent != view.arena.root && !wrapped_definitions(view, parent).is_empty() {
        parent = view.parent(parent)?;
    }
    Some(parent)
}

pub(crate) fn derive(sides: &Sides<'_>, map: &Mapping) -> Vec<NodeAction> {
    let mut out = Vec::new();
    for view in sides.old.iter().flatten() {
        let file = view.file;
        for id in 0..view.arena.len() as NodeId {
            let loc = Loc::new(file, id);
            let Some(partner) = map.of_old(loc) else {
                if starts_region(view, id, |p| map.old_matched(Loc::new(file, p))) {
                    out.push(NodeAction::Deleted(loc));
                }
                continue;
            };
            let new_view = sides.new_view(partner.file);
            let (a, b) = (view.arena.node(id), new_view.arena.node(partner.node));
            if a.children.is_empty()
                && b.children.is_empty()
                && (a.label != b.label || a.kind != b.kind)
            {
                out.push(NodeAction::Updated(loc, partner));
            }
            if id == view.arena.root {
                continue;
            }
            // Definitions are anchored above their wrappers, so adding or
            // removing `export` around a definition is not a move.
            let (pa, pb) = if view.def_at.contains_key(&id) {
                (anchor(view, id), anchor(new_view, partner.node))
            } else {
                (a.parent, b.parent)
            };
            let parent_kept = match (pa, pb) {
                (Some(pa), Some(pb)) => {
                    map.of_old(Loc::new(file, pa)) == Some(Loc::new(partner.file, pb))
                }
                _ => false,
            };
            if !parent_kept {
                out.push(NodeAction::Moved(loc, partner));
            }
        }
        reordered_children(sides, map, view, &mut out);
    }
    for view in sides.new.iter().flatten() {
        let file = view.file;
        for id in 0..view.arena.len() as NodeId {
            let loc = Loc::new(file, id);
            if !map.new_matched(loc)
                && starts_region(view, id, |p| map.new_matched(Loc::new(file, p)))
            {
                out.push(NodeAction::Inserted(loc));
            }
        }
    }
    out
}

/// Children that kept their parent but not their relative order: everything
/// outside the longest increasing subsequence of partner positions. Pairs
/// with equal hashes are skipped: their order difference is canonical
/// (unordered children such as import specifiers).
fn reordered_children(
    sides: &Sides<'_>,
    map: &Mapping,
    view: &FileView<'_>,
    out: &mut Vec<NodeAction>,
) {
    for u in 0..view.arena.len() as NodeId {
        let Some(v) = map.of_old(Loc::new(view.file, u)) else {
            continue;
        };
        let new_view = sides.new_view(v.file);
        if view.hash(u) == new_view.hash(v.node) {
            continue;
        }
        let new_children = new_view.children(v.node);
        let kept: Vec<(NodeId, Loc, usize)> = view
            .children(u)
            .iter()
            .filter_map(|&c| {
                let p = map.of_old(Loc::new(view.file, c))?;
                if p.file != v.file {
                    return None;
                }
                let position = new_children.iter().position(|&n| n == p.node)?;
                Some((c, p, position))
            })
            .collect();
        if kept.len() < 2 {
            continue;
        }
        let positions: Vec<usize> = kept.iter().map(|k| k.2).collect();
        let in_lis = longest_increasing(&positions);
        for (k, &(c, p, _)) in kept.iter().enumerate() {
            if !in_lis[k] {
                out.push(NodeAction::Moved(Loc::new(view.file, c), p));
            }
        }
    }
}

/// Marks the members of one longest strictly increasing subsequence.
pub(crate) fn longest_increasing(values: &[usize]) -> Vec<bool> {
    let n = values.len();
    // tails[k] = index of the smallest tail of an increasing run of length k+1.
    let mut tails: Vec<usize> = Vec::new();
    let mut previous = vec![usize::MAX; n];
    for i in 0..n {
        let k = tails.partition_point(|&t| values[t] < values[i]);
        if k > 0 {
            previous[i] = tails[k - 1];
        }
        if k == tails.len() {
            tails.push(i);
        } else {
            tails[k] = i;
        }
    }
    let mut marks = vec![false; n];
    let mut cursor = tails.last().copied();
    while let Some(i) = cursor {
        marks[i] = true;
        cursor = (previous[i] != usize::MAX).then(|| previous[i]);
    }
    marks
}

#[cfg(test)]
mod tests {
    use super::longest_increasing;

    #[test]
    fn lis_marks_the_kept_order() {
        assert_eq!(longest_increasing(&[0, 1, 2]), [true, true, true]);
        assert_eq!(longest_increasing(&[2, 0, 1]), [false, true, true]);
        assert_eq!(longest_increasing(&[1, 2, 0]), [true, true, false]);
        assert!(longest_increasing(&[]).is_empty());
    }
}
