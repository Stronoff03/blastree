//! PR-wide matching of definitions across files: exact moves (phase B) and
//! similarity-based moves (phase D), SPEC §6.4.

use std::collections::HashMap;

use blastree_ast::{Hash32, NodeId, SemanticRole};

use crate::{
    matcher::Matcher,
    model::DiffOptions,
    tree::{FileView, Loc, Mapping, Ratio, Sides},
};

/// An unmatched definition that is not inside another pooled definition.
struct PoolEntry {
    file: u32,
    node: NodeId,
    hash: Hash32,
    name: String,
    path: String,
    line: u32,
    family: u8,
}

impl PoolEntry {
    fn order_key(&self) -> (&str, u32, NodeId) {
        (&self.path, self.line, self.node)
    }
}

fn family(role: SemanticRole) -> u8 {
    match role {
        SemanticRole::FunctionDef | SemanticRole::MethodDef => 0,
        SemanticRole::ClassOrStructDef => 1,
        SemanticRole::InterfaceOrTraitDef | SemanticRole::TypeAliasDef => 2,
        _ => 3,
    }
}

/// Maximal unmatched definitions of one side, sorted by (path, line).
fn pool(views: &[Option<FileView<'_>>], matched: impl Fn(Loc) -> bool) -> Vec<PoolEntry> {
    let mut out = Vec::new();
    for view in views.iter().flatten() {
        let mut defs: Vec<usize> = (0..view.defs().len()).collect();
        defs.sort_by_key(|&i| (view.def(i).node, i));
        let mut pooled: Vec<NodeId> = Vec::new();
        for i in defs {
            let def = view.def(i);
            if matched(Loc::new(view.file, def.node)) {
                continue;
            }
            while pooled
                .last()
                .is_some_and(|&top| !view.contains(top, def.node))
            {
                pooled.pop();
            }
            if !pooled.is_empty() {
                continue;
            }
            pooled.push(def.node);
            out.push(PoolEntry {
                file: view.file,
                node: def.node,
                hash: view.hash(def.node),
                name: def.name.clone(),
                path: view.arena.file_path.clone(),
                line: def.span.start_line,
                family: family(def.role),
            });
        }
    }
    out.sort_by(|a, b| a.order_key().cmp(&b.order_key()));
    out
}

/// Phase B: unmatched definitions with bit-identical hashes in different
/// files are paired one-to-one, the same name first, then in (path, line)
/// order.
pub(crate) fn exact_moves(sides: &Sides<'_>, map: &mut Mapping, options: &DiffOptions) {
    let olds = pool(&sides.old, |l| map.old_matched(l));
    let news = pool(&sides.new, |l| map.new_matched(l));
    let mut by_hash: HashMap<Hash32, Vec<usize>> = HashMap::new();
    for (j, n) in news.iter().enumerate() {
        by_hash.entry(n.hash).or_default().push(j);
    }
    let mut used_old = vec![false; olds.len()];
    let mut used_new = vec![false; news.len()];
    for same_name_only in [true, false] {
        for (i, o) in olds.iter().enumerate() {
            if used_old[i] {
                continue;
            }
            let Some(group) = by_hash.get(&o.hash) else {
                continue;
            };
            let found = group.iter().copied().find(|&j| {
                !used_new[j]
                    && news[j].file != o.file
                    && (!same_name_only || news[j].name == o.name)
            });
            if let Some(j) = found {
                used_old[i] = true;
                used_new[j] = true;
                let mut matcher = Matcher {
                    old: sides.old_view(o.file),
                    new: sides.new_view(news[j].file),
                    map: &mut *map,
                    options,
                };
                matcher.map_isomorphic(o.node, news[j].node);
            }
        }
    }
}

/// Multiset of the hashes of all descendants with height >= 2, sorted.
fn bag(view: &FileView<'_>, root: NodeId) -> Vec<Hash32> {
    let mut bag: Vec<Hash32> = view
        .arena
        .subtree_range(root)
        .skip(1)
        .filter(|&id| view.height(id) >= 2)
        .map(|id| view.hash(id))
        .collect();
    bag.sort_unstable();
    bag
}

/// Identifier kinds whose names are ignored by the shape hash.
const LOCAL_NAME_KINDS: [&str; 3] = [
    "identifier",
    "shorthand_property_identifier",
    "shorthand_property_identifier_pattern",
];

/// FNV-1a, a small deterministic hash for shape bags.
struct Fnv(u64);

impl Fnv {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 ^= u64::from(b);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
        // Separator, so that consecutive fields cannot run together.
        self.0 ^= 0xff;
        self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
    }
}

/// Like [`bag`], but over hashes that ignore identifier names: a definition
/// moved with its local variables renamed keeps most of its shape bag.
fn shape_bag(view: &FileView<'_>, root: NodeId) -> Vec<u64> {
    let size = view.size(root) as usize;
    let mut shapes = vec![0u64; size];
    for id in view.arena.subtree_range(root).rev() {
        let node = view.arena.node(id);
        let mut h = Fnv::new();
        h.write(node.kind.as_bytes());
        if !LOCAL_NAME_KINDS.contains(&node.kind) {
            h.write(node.label.as_deref().unwrap_or("").as_bytes());
        }
        for &c in &node.children {
            h.write(&shapes[(c - root) as usize].to_le_bytes());
        }
        shapes[(id - root) as usize] = h.0;
    }
    let mut bag: Vec<u64> = view
        .arena
        .subtree_range(root)
        .skip(1)
        .filter(|&id| view.height(id) >= 2)
        .map(|id| shapes[(id - root) as usize])
        .collect();
    bag.sort_unstable();
    bag
}

fn name_counts(entries: &[PoolEntry]) -> HashMap<&str, u32> {
    let mut counts: HashMap<&str, u32> = HashMap::new();
    for e in entries {
        *counts.entry(e.name.as_str()).or_default() += 1;
    }
    counts
}

/// Dice similarity of two sorted multisets.
fn bag_similarity<T: Ord>(a: &[T], b: &[T]) -> Ratio {
    let (mut i, mut j, mut common) = (0, 0, 0u64);
    while i < a.len() && j < b.len() {
        match a[i].cmp(&b[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                common += 1;
                i += 1;
                j += 1;
            }
        }
    }
    Ratio::new(2 * common, (a.len() + b.len()) as u64)
}

/// Phase D: the remaining definitions are paired by hash-bag similarity,
/// which needs no prior matching between the two subtrees. Each accepted
/// pair is then matched internally with phases A and C.
pub(crate) fn similar_moves(sides: &Sides<'_>, map: &mut Mapping, options: &DiffOptions) {
    let olds = pool(&sides.old, |l| map.old_matched(l));
    let news = pool(&sides.new, |l| map.new_matched(l));
    if olds.is_empty() || news.is_empty() {
        return;
    }
    let old_bags: Vec<_> = olds
        .iter()
        .map(|o| bag(sides.old_view(o.file), o.node))
        .collect();
    let new_bags: Vec<_> = news
        .iter()
        .map(|n| bag(sides.new_view(n.file), n.node))
        .collect();
    let (old_names, new_names) = (name_counts(&olds), name_counts(&news));

    let mut candidates: Vec<(Ratio, usize, usize)> = Vec::new();
    for (i, o) in olds.iter().enumerate() {
        for (j, n) in news.iter().enumerate() {
            if o.family != n.family {
                continue;
            }
            let sim = bag_similarity(&old_bags[i], &new_bags[j]);
            let unique_same_name = o.name == n.name
                && old_names[o.name.as_str()] == 1
                && new_names[n.name.as_str()] == 1;
            if unique_same_name {
                // Same unique name: local renames must not hide the move.
                let shape = bag_similarity(
                    &shape_bag(sides.old_view(o.file), o.node),
                    &shape_bag(sides.new_view(n.file), n.node),
                );
                let best = sim.max(shape);
                if best.at_least_percent(options.bag_same_name_min_percent) {
                    candidates.push((best, i, j));
                }
            } else if sim.at_least_percent(options.bag_min_percent) {
                candidates.push((sim, i, j));
            }
        }
    }
    candidates.sort_by(|x, y| {
        y.0.cmp(&x.0)
            .then_with(|| olds[x.1].order_key().cmp(&olds[y.1].order_key()))
            .then_with(|| news[x.2].order_key().cmp(&news[y.2].order_key()))
    });

    let mut used_old = vec![false; olds.len()];
    let mut used_new = vec![false; news.len()];
    for (_, i, j) in candidates {
        if used_old[i] || used_new[j] {
            continue;
        }
        used_old[i] = true;
        used_new[j] = true;
        let (o, n) = (&olds[i], &news[j]);
        let (old_view, new_view) = (sides.old_view(o.file), sides.new_view(n.file));
        for id in old_view.arena.subtree_range(o.node) {
            map.unlink_old(Loc::new(o.file, id));
        }
        for id in new_view.arena.subtree_range(n.node) {
            map.unlink_new(Loc::new(n.file, id));
        }
        let mut matcher = Matcher {
            old: old_view,
            new: new_view,
            map: &mut *map,
            options,
        };
        matcher.link(o.node, n.node);
        matcher.top_down(o.node, n.node);
        matcher.bottom_up(o.node, n.node);
    }
}
