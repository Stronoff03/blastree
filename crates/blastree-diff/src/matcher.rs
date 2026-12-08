//! In-file matching: GumTree top-down (phase A) and bottom-up with recovery
//! (phase C), SPEC §6.4. Both work on a pair of subtrees so that PR-wide
//! moves can reuse them.

use std::collections::{BTreeMap, HashMap, HashSet};

use blastree_ast::{Hash32, NodeId};

use crate::{
    grammar,
    model::DiffOptions,
    tree::{FileView, Loc, Mapping, Ratio},
};

/// Above this many LCS cells, recovery falls back to an in-order greedy match.
const MAX_LCS_CELLS: usize = 4_000_000;

pub(crate) struct Matcher<'m, 'a> {
    pub old: &'m FileView<'a>,
    pub new: &'m FileView<'a>,
    pub map: &'m mut Mapping,
    pub options: &'m DiffOptions,
}

impl Matcher<'_, '_> {
    fn ol(&self, id: NodeId) -> Loc {
        Loc::new(self.old.file, id)
    }

    fn nl(&self, id: NodeId) -> Loc {
        Loc::new(self.new.file, id)
    }

    fn old_matched(&self, id: NodeId) -> bool {
        self.map.old_matched(self.ol(id))
    }

    fn new_matched(&self, id: NodeId) -> bool {
        self.map.new_matched(self.nl(id))
    }

    /// Partner of an old node, if it is in this matcher's new file.
    fn partner_in_new(&self, id: NodeId) -> Option<NodeId> {
        self.map
            .of_old(self.ol(id))
            .filter(|l| l.file == self.new.file)
            .map(|l| l.node)
    }

    pub fn link(&mut self, old: NodeId, new: NodeId) {
        let (o, n) = (self.ol(old), self.nl(new));
        self.map.link(o, n);
    }

    /// Maps two isomorphic subtrees node by node. Children are paired by hash,
    /// preferring the same position, so reordered unordered children (such
    /// as import specifiers) pair correctly.
    pub fn map_isomorphic(&mut self, old: NodeId, new: NodeId) {
        let mut stack = vec![(old, new)];
        while let Some((a, b)) = stack.pop() {
            self.link(a, b);
            let (ca, cb) = (self.old.children(a), self.new.children(b));
            let mut used = vec![false; cb.len()];
            for (i, &x) in ca.iter().enumerate() {
                let hx = self.old.hash(x);
                let same_position = i < cb.len() && !used[i] && self.new.hash(cb[i]) == hx;
                let j = if same_position {
                    Some(i)
                } else {
                    (0..cb.len()).find(|&j| !used[j] && self.new.hash(cb[j]) == hx)
                };
                if let Some(j) = j {
                    used[j] = true;
                    stack.push((x, cb[j]));
                }
            }
        }
    }

    /// Dice similarity of two subtrees over the current mapping.
    pub fn dice(&self, u: NodeId, v: NodeId) -> Ratio {
        let common = self
            .old
            .arena
            .subtree_range(u)
            .skip(1)
            .filter(|&x| {
                self.partner_in_new(x)
                    .is_some_and(|p| p != v && self.new.contains(v, p))
            })
            .count() as u64;
        let total = u64::from(self.old.size(u) - 1) + u64::from(self.new.size(v) - 1);
        Ratio::new(2 * common, total)
    }

    /// Position of `id` relative to the root, for deterministic tie-breaks.
    fn distance(&self, old: NodeId, old_root: NodeId, new: NodeId, new_root: NodeId) -> u32 {
        (old - old_root).abs_diff(new - new_root)
    }

    // ------------------------------------------------------------ phase A

    pub fn top_down(&mut self, old_root: NodeId, new_root: NodeId) {
        let min = self.options.min_height;
        let mut l1 = HeightQueue::default();
        let mut l2 = HeightQueue::default();
        // Roots linked beforehand (PR-wide moves) are opened right away.
        if self.old_matched(old_root) {
            self.open_old(&mut l1, old_root);
        } else {
            l1.push(self.old.height(old_root), old_root);
        }
        if self.new_matched(new_root) {
            self.open_new(&mut l2, new_root);
        } else {
            l2.push(self.new.height(new_root), new_root);
        }
        let mut candidates: Vec<(NodeId, NodeId)> = Vec::new();

        loop {
            let (h1, h2) = (l1.peek(), l2.peek());
            if h1.min(h2) < min {
                break;
            }
            if h1 > h2 {
                for id in l1.pop() {
                    self.open_old(&mut l1, id);
                }
                continue;
            }
            if h2 > h1 {
                for id in l2.pop() {
                    self.open_new(&mut l2, id);
                }
                continue;
            }
            let (hs1, hs2) = (l1.pop(), l2.pop());
            let mut g1: HashMap<Hash32, Vec<NodeId>> = HashMap::new();
            let mut g2: HashMap<Hash32, Vec<NodeId>> = HashMap::new();
            for &t in &hs1 {
                g1.entry(self.old.hash(t)).or_default().push(t);
            }
            for &t in &hs2 {
                g2.entry(self.new.hash(t)).or_default().push(t);
            }
            let mut ambiguous_old = HashSet::new();
            let mut ambiguous_new = HashSet::new();
            for &t1 in &hs1 {
                let hash = self.old.hash(t1);
                let Some(group2) = g2.get(&hash) else {
                    continue;
                };
                if g1[&hash].len() == 1 && group2.len() == 1 {
                    self.map_isomorphic(t1, group2[0]);
                } else {
                    for &t2 in group2 {
                        candidates.push((t1, t2));
                        ambiguous_new.insert(t2);
                    }
                    ambiguous_old.insert(t1);
                }
            }
            for &t1 in &hs1 {
                if !self.old_matched(t1) && !ambiguous_old.contains(&t1) {
                    self.open_old(&mut l1, t1);
                }
            }
            for &t2 in &hs2 {
                if !self.new_matched(t2) && !ambiguous_new.contains(&t2) {
                    self.open_new(&mut l2, t2);
                }
            }
        }

        // Ambiguous candidates: best parent similarity first, then the
        // closest position, then node order. A part of one definition is not
        // matched into another (`pub` of one struct onto another's).
        let mut scored: Vec<(Ratio, u32, NodeId, NodeId)> = candidates
            .into_iter()
            .filter(|&(a, b)| self.same_scope(a, b))
            .map(|(a, b)| {
                let parents = (a != old_root && b != new_root)
                    .then(|| self.old.parent(a).zip(self.new.parent(b)))
                    .flatten();
                let sim = parents.map_or(Ratio::new(0, 0), |(pa, pb)| self.dice(pa, pb));
                (sim, self.distance(a, old_root, b, new_root), a, b)
            })
            .collect();
        scored.sort_by(|x, y| {
            y.0.cmp(&x.0)
                .then(x.1.cmp(&y.1))
                .then(x.2.cmp(&y.2))
                .then(x.3.cmp(&y.3))
        });
        for (_, _, a, b) in scored {
            if !self.old_matched(a) && !self.new_matched(b) {
                self.map_isomorphic(a, b);
            }
        }
    }

    fn open_old(&self, queue: &mut HeightQueue, id: NodeId) {
        for &c in self.old.children(id) {
            if !self.old_matched(c) {
                queue.push(self.old.height(c), c);
            }
        }
    }

    fn open_new(&self, queue: &mut HeightQueue, id: NodeId) {
        for &c in self.new.children(id) {
            if !self.new_matched(c) {
                queue.push(self.new.height(c), c);
            }
        }
    }

    // ------------------------------------------------------------ phase C

    pub fn bottom_up(&mut self, old_root: NodeId, new_root: NodeId) {
        for t1 in self.old.post_order(old_root) {
            if t1 == old_root || self.old_matched(t1) || self.old.children(t1).is_empty() {
                continue;
            }
            if let Some(t2) = self.best_candidate(t1, old_root, new_root) {
                self.link(t1, t2);
                self.recovery(t1, t2);
            }
        }
        if !self.old_matched(old_root) && !self.new_matched(new_root) {
            self.link(old_root, new_root);
        }
        if self.partner_in_new(old_root) == Some(new_root) {
            self.recovery(old_root, new_root);
        }
    }

    /// Candidates are unmatched ancestors (of the same kind) of the partners
    /// of `t1`'s matched descendants; the one with the best Dice wins.
    fn best_candidate(&self, t1: NodeId, old_root: NodeId, new_root: NodeId) -> Option<NodeId> {
        let kind = self.old.kind(t1);
        let mut counts: HashMap<NodeId, u64> = HashMap::new();
        for x in self.old.arena.subtree_range(t1).skip(1) {
            let Some(p) = self.partner_in_new(x) else {
                continue;
            };
            if !self.new.contains(new_root, p) {
                continue;
            }
            let mut ancestor = self.new.parent(p);
            while let Some(a) = ancestor {
                if a == new_root || !self.new.contains(new_root, a) {
                    break;
                }
                if !self.new_matched(a) && self.new.kind(a) == kind {
                    *counts.entry(a).or_default() += 1;
                }
                ancestor = self.new.parent(a);
            }
        }
        let desc1 = u64::from(self.old.size(t1) - 1);
        let mut best: Option<(Ratio, u32, NodeId)> = None;
        let is_def = self.old.def_of(t1).is_some();
        for (&t2, &common) in &counts {
            if !is_def && !self.same_scope(t1, t2) || !self.same_member(t1, t2) {
                continue;
            }
            let desc2 = u64::from(self.new.size(t2) - 1);
            let dice = Ratio::new(2 * common, desc1 + desc2);
            if !dice.at_least_percent(self.threshold(t1, t2)) {
                continue;
            }
            let distance = self.distance(t1, old_root, t2, new_root);
            let better = match best {
                None => true,
                Some((bd, bdist, bid)) => {
                    dice > bd || (dice == bd && (distance, t2) < (bdist, bid))
                }
            };
            if better {
                best = Some((dice, distance, t2));
            }
        }
        best.map(|(_, _, t2)| t2)
    }

    /// Definitions with different names need more similarity (rename detection).
    fn threshold(&self, a: NodeId, b: NodeId) -> u32 {
        if self.same_def_identity(a, b) {
            self.options.dice_min_percent
        } else {
            self.options.rename_dice_min_percent
        }
    }

    /// Neither node is a definition, or both are definitions with one name.
    fn same_def_identity(&self, a: NodeId, b: NodeId) -> bool {
        match (self.old.def_of(a), self.new.def_of(b)) {
            (None, None) => true,
            (Some(x), Some(y)) => x.name == y.name,
            _ => false,
        }
    }

    /// Members identified by name (Go struct fields and interface methods)
    /// match only a member of the same name; other nodes always may.
    fn same_member(&self, a: NodeId, b: NodeId) -> bool {
        grammar::member_name(self.old.arena, a) == grammar::member_name(self.new.arena, b)
    }

    /// Whether the definitions around `a` (old) and `b` (new) may be
    /// partners, so that a part of one definition is not matched into
    /// another, such as a deleted function's parameter onto a parameter that
    /// another function gained. A definition that is already matched accepts
    /// only its partner. Two unmatched ones need the same qualified name, or
    /// neither name may exist on the other side (a rename).
    fn same_scope(&self, a: NodeId, b: NodeId) -> bool {
        let (sa, sb) = (self.old.scope(a), self.new.scope(b));
        let da = sa.map(|i| self.old.def(i));
        let db = sb.map(|i| self.new.def(i));
        let pa = da.and_then(|d| self.map.of_old(self.ol(d.node)));
        let pb = db.and_then(|d| self.map.of_new(self.nl(d.node)));
        if pa.is_some() || pb.is_some() {
            return match (da, db) {
                (Some(x), Some(y)) => pa == Some(self.nl(y.node)) && pb == Some(self.ol(x.node)),
                _ => false,
            };
        }
        match (da, db) {
            (Some(x), Some(y)) => {
                x.qualified_name == y.qualified_name
                    || (!self.new.names.contains(x.qualified_name.as_str())
                        && !self.old.names.contains(y.qualified_name.as_str()))
            }
            _ => true,
        }
    }

    /// Same kind, or two anonymous leaf tokens in the same field (operators
    /// such as `>` and `>=`, keywords such as `let` and `const`).
    fn kinds_compatible(&self, a: NodeId, b: NodeId) -> bool {
        let (na, nb) = (self.old.arena.node(a), self.new.arena.node(b));
        na.kind == nb.kind
            || (na.children.is_empty()
                && nb.children.is_empty()
                && !na.is_named
                && !nb.is_named
                && na.field.is_some()
                && na.field == nb.field)
    }

    /// Matches the unmatched children of a matched pair in three LCS passes:
    /// equal hash, equal kind and label, compatible kind. Pairs found by the
    /// last two passes are recovered recursively.
    pub fn recovery(&mut self, u: NodeId, v: NodeId) {
        let mut stack = vec![(u, v)];
        while let Some((u, v)) = stack.pop() {
            for pass in 0..3 {
                let a: Vec<NodeId> = self
                    .old
                    .children(u)
                    .iter()
                    .copied()
                    .filter(|&c| !self.old_matched(c))
                    .collect();
                let b: Vec<NodeId> = self
                    .new
                    .children(v)
                    .iter()
                    .copied()
                    .filter(|&c| !self.new_matched(c))
                    .collect();
                if a.is_empty() || b.is_empty() {
                    break;
                }
                // A wrapper such as `export ...` carries the identity of the
                // definitions it wraps, so an export of one function is not
                // recovered as an edit of an export of another.
                let (wa, wb): (WrappedNames<'_>, WrappedNames<'_>) = if pass == 0 {
                    Default::default()
                } else {
                    (
                        a.iter().map(|&x| (x, wrapped_names(self.old, x))).collect(),
                        b.iter().map(|&y| (y, wrapped_names(self.new, y))).collect(),
                    )
                };
                let same = |x: NodeId, y: NodeId| {
                    self.same_def_identity(x, y) && wa[&x] == wb[&y] && self.same_member(x, y)
                };
                let pairs = lcs(&a, &b, |x, y| match pass {
                    0 => self.old.hash(x) == self.new.hash(y),
                    1 => {
                        self.old.kind(x) == self.new.kind(y)
                            && self.old.arena.label(x) == self.new.arena.label(y)
                            && same(x, y)
                    }
                    _ => self.kinds_compatible(x, y) && same(x, y),
                });
                for (x, y) in pairs {
                    if pass == 0 {
                        self.map_isomorphic(x, y);
                    } else {
                        self.link(x, y);
                        stack.push((x, y));
                    }
                }
            }
        }
    }
}

/// Node -> names of the definitions it wraps.
type WrappedNames<'a> = HashMap<NodeId, Vec<&'a str>>;

/// Names of the definitions a wrapper node wraps (empty for other nodes).
fn wrapped_names<'a>(view: &FileView<'a>, id: NodeId) -> Vec<&'a str> {
    let mut names: Vec<&str> = crate::aggregate::wrapped_definitions(view, id)
        .into_iter()
        .map(|k| view.def(k).name.as_str())
        .collect();
    names.sort_unstable();
    names
}

/// Nodes grouped by height, highest first.
#[derive(Default)]
struct HeightQueue {
    buckets: BTreeMap<u32, Vec<NodeId>>,
}

impl HeightQueue {
    fn push(&mut self, height: u32, id: NodeId) {
        self.buckets.entry(height).or_default().push(id);
    }

    fn peek(&self) -> u32 {
        self.buckets.keys().next_back().copied().unwrap_or(0)
    }

    fn pop(&mut self) -> Vec<NodeId> {
        let mut ids = self
            .buckets
            .pop_last()
            .map(|(_, ids)| ids)
            .unwrap_or_default();
        ids.sort_unstable();
        ids.dedup();
        ids
    }
}

/// Longest common subsequence of `a` and `b` under `eq`, as index-ordered pairs.
pub(crate) fn lcs<T: Copy>(a: &[T], b: &[T], eq: impl Fn(T, T) -> bool) -> Vec<(T, T)> {
    let (n, m) = (a.len(), b.len());
    if n == 0 || m == 0 {
        return Vec::new();
    }
    if n.saturating_mul(m) > MAX_LCS_CELLS {
        let mut out = Vec::new();
        let mut j = 0;
        for &x in a {
            if let Some(k) = (j..m).find(|&k| eq(x, b[k])) {
                out.push((x, b[k]));
                j = k + 1;
            }
        }
        return out;
    }
    // table[i][j] = LCS length of a[i..] and b[j..].
    let width = m + 1;
    let mut table = vec![0u32; (n + 1) * width];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            table[i * width + j] = if eq(a[i], b[j]) {
                table[(i + 1) * width + j + 1] + 1
            } else {
                table[(i + 1) * width + j].max(table[i * width + j + 1])
            };
        }
    }
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if eq(a[i], b[j]) && table[i * width + j] == table[(i + 1) * width + j + 1] + 1 {
            out.push((a[i], b[j]));
            i += 1;
            j += 1;
        } else if table[(i + 1) * width + j] >= table[i * width + j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::lcs;

    #[test]
    fn lcs_keeps_order() {
        let a = [1, 2, 3, 4, 5];
        let b = [2, 9, 4, 5, 1];
        assert_eq!(lcs(&a, &b, |x, y| x == y), [(2, 2), (4, 4), (5, 5)]);
        assert!(lcs(&a, &[], |x: i32, y| x == y).is_empty());
    }
}
