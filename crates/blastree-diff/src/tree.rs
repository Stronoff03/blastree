//! Per-file lookup tables and the PR-wide node mapping.

use std::collections::{HashMap, HashSet};

use blastree_ast::{AstArena, Hash32, NodeId, ParsedFile, SymbolDef};

/// A node in one file of one side (base or head). `file` is the index of the
/// file pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Loc {
    pub file: u32,
    pub node: NodeId,
}

impl Loc {
    pub fn new(file: u32, node: NodeId) -> Self {
        Self { file, node }
    }
}

/// One parsed file with the lookups the matcher and aggregation need.
pub(crate) struct FileView<'a> {
    pub file: u32,
    pub parsed: &'a ParsedFile,
    pub arena: &'a AstArena,
    /// Definition index by its definition node.
    pub def_at: HashMap<NodeId, usize>,
    /// Innermost definition containing each node.
    pub owner: Vec<Option<usize>>,
    /// Qualified names of the definitions.
    pub names: HashSet<&'a str>,
}

impl<'a> FileView<'a> {
    pub fn new(file: u32, parsed: &'a ParsedFile) -> Self {
        let arena = &parsed.arena;
        let defs = &parsed.definitions;
        let mut owner = vec![None; arena.len()];
        let mut order: Vec<usize> = (0..defs.len()).collect();
        // Pre-order: nested definitions come later and overwrite their range.
        order.sort_by_key(|&i| (defs[i].node, i));
        let mut def_at = HashMap::new();
        for i in order {
            def_at.entry(defs[i].node).or_insert(i);
            for id in arena.subtree_range(defs[i].node) {
                owner[id as usize] = Some(i);
            }
        }
        Self {
            file,
            parsed,
            arena,
            def_at,
            owner,
            names: defs.iter().map(|d| d.qualified_name.as_str()).collect(),
        }
    }

    pub fn defs(&self) -> &'a [SymbolDef] {
        &self.parsed.definitions
    }

    pub fn def(&self, index: usize) -> &'a SymbolDef {
        &self.parsed.definitions[index]
    }

    /// The definition whose definition node is `id`.
    pub fn def_of(&self, id: NodeId) -> Option<&'a SymbolDef> {
        self.def_at.get(&id).map(|&i| self.def(i))
    }

    pub fn hash(&self, id: NodeId) -> Hash32 {
        self.arena.node(id).subtree_hash
    }

    pub fn size(&self, id: NodeId) -> u32 {
        self.arena.node(id).size
    }

    pub fn height(&self, id: NodeId) -> u32 {
        self.arena.node(id).height
    }

    pub fn kind(&self, id: NodeId) -> &'static str {
        self.arena.node(id).kind
    }

    pub fn children(&self, id: NodeId) -> &'a [NodeId] {
        &self.arena.node(id).children
    }

    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        self.arena.node(id).parent
    }

    pub fn contains(&self, ancestor: NodeId, id: NodeId) -> bool {
        self.arena.contains(ancestor, id)
    }

    /// Innermost definition around `id`, not counting `id` itself.
    pub fn scope(&self, id: NodeId) -> Option<usize> {
        self.parent(id).and_then(|p| self.owner[p as usize])
    }

    /// Owner of `id`'s parent: the definition a definition node is nested in.
    pub fn enclosing_def(&self, def_index: usize) -> Option<usize> {
        let node = self.def(def_index).node;
        self.parent(node).and_then(|p| self.owner[p as usize])
    }

    /// Nodes of the subtree of `root` in post-order.
    pub fn post_order(&self, root: NodeId) -> Vec<NodeId> {
        let mut out = Vec::with_capacity(self.size(root) as usize);
        let mut stack = vec![(root, false)];
        while let Some((id, expanded)) = stack.pop() {
            if expanded {
                out.push(id);
            } else {
                stack.push((id, true));
                for &child in self.children(id).iter().rev() {
                    stack.push((child, false));
                }
            }
        }
        out
    }
}

/// Both sides of the pull request, indexed by file pair.
pub(crate) struct Sides<'a> {
    pub old: Vec<Option<FileView<'a>>>,
    pub new: Vec<Option<FileView<'a>>>,
}

impl<'a> Sides<'a> {
    pub fn old_view(&self, file: u32) -> &FileView<'a> {
        self.old[file as usize]
            .as_ref()
            .expect("old side of file pair is missing")
    }

    pub fn new_view(&self, file: u32) -> &FileView<'a> {
        self.new[file as usize]
            .as_ref()
            .expect("new side of file pair is missing")
    }
}

/// The node mapping `M`, kept one-to-one across the whole pull request.
pub(crate) struct Mapping {
    old: Vec<Vec<Option<Loc>>>,
    new: Vec<Vec<Option<Loc>>>,
}

impl Mapping {
    pub fn new(sides: &Sides<'_>) -> Self {
        let sizes = |views: &[Option<FileView<'_>>]| {
            views
                .iter()
                .map(|v| vec![None; v.as_ref().map_or(0, |v| v.arena.len())])
                .collect()
        };
        Self {
            old: sizes(&sides.old),
            new: sizes(&sides.new),
        }
    }

    pub fn of_old(&self, loc: Loc) -> Option<Loc> {
        self.old[loc.file as usize][loc.node as usize]
    }

    pub fn of_new(&self, loc: Loc) -> Option<Loc> {
        self.new[loc.file as usize][loc.node as usize]
    }

    pub fn old_matched(&self, loc: Loc) -> bool {
        self.of_old(loc).is_some()
    }

    pub fn new_matched(&self, loc: Loc) -> bool {
        self.of_new(loc).is_some()
    }

    /// Maps `old` to `new`, dropping any previous partner of either node.
    pub fn link(&mut self, old: Loc, new: Loc) {
        self.unlink_old(old);
        self.unlink_new(new);
        self.old[old.file as usize][old.node as usize] = Some(new);
        self.new[new.file as usize][new.node as usize] = Some(old);
    }

    pub fn unlink_old(&mut self, old: Loc) {
        if let Some(partner) = self.old[old.file as usize][old.node as usize].take() {
            self.new[partner.file as usize][partner.node as usize] = None;
        }
    }

    pub fn unlink_new(&mut self, new: Loc) {
        if let Some(partner) = self.new[new.file as usize][new.node as usize].take() {
            self.old[partner.file as usize][partner.node as usize] = None;
        }
    }
}

/// An exact fraction for deterministic similarity comparisons.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Ratio {
    pub num: u64,
    pub den: u64,
}

impl Ratio {
    pub fn new(num: u64, den: u64) -> Self {
        if den == 0 {
            Self { num: 0, den: 1 }
        } else {
            Self { num, den }
        }
    }

    pub fn at_least_percent(self, percent: u32) -> bool {
        self.num * 100 >= u64::from(percent) * self.den
    }
}

impl PartialEq for Ratio {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == std::cmp::Ordering::Equal
    }
}

impl Eq for Ratio {}

impl PartialOrd for Ratio {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Ratio {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (u128::from(self.num) * u128::from(other.den))
            .cmp(&(u128::from(other.num) * u128::from(self.den)))
    }
}
