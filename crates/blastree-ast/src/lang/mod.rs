//! Language adapters (SPEC §5.4).

mod ecmascript;
mod go;
mod python;
mod rust;

use tree_sitter::Node;

use crate::{
    symbols::{EntryPointHint, MODULE_SYMBOL, SymbolDef, SymbolReference},
    types::{AstArena, Hash32, LanguageId, NodeId, SemanticRole, TriviaKind},
};

/// What the IR builder does with a tree-sitter node (SPEC §6.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeTreatment {
    /// A normal node.
    Keep,
    /// A delimiter token whose information is already in the parent kind.
    Drop,
    /// Replaced by its only named child (redundant grouping parentheses).
    Unwrap,
    /// Replaced by its child in this field; the other children are dropped
    /// (a redundant part of an equivalent longer spelling, such as the
    /// element type that `gofmt -s` removes from `[]T{T{}}`).
    UnwrapField(&'static str),
    /// Collapsed into one leaf with a canonical label (string, number...).
    Atomic,
    /// Excluded from the hash and recorded in the cosmetic channel.
    Trivia(TriviaKind),
}

/// Kind and label of an atomic leaf.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AtomicLeaf {
    pub kind: &'static str,
    pub label: String,
}

/// Synthetic wrapper nodes inserted around a node so that two equivalent
/// spellings get the same tree, e.g. `x => x` and `(x) => x`.
#[derive(Debug, Clone, Copy)]
pub struct SyntheticWrap {
    /// Wrapper kinds from outermost to innermost, each with its field name.
    pub layers: &'static [(&'static str, Option<&'static str>)],
    /// Field name of the wrapped node inside the innermost wrapper.
    pub inner_field: Option<&'static str>,
}

/// Children whose order does not matter for the hash.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unordered {
    No,
    All,
    Field(&'static str),
}

/// Everything the engine needs to know about one language. Adding a language
/// means implementing this trait; the core engine does not change.
pub trait LanguageAdapter: Send + Sync {
    fn language(&self) -> LanguageId;
    fn tree_sitter_language(&self) -> tree_sitter::Language;

    // --- Called while building the IR (on tree-sitter nodes) ---

    fn treatment(&self, node: &Node<'_>, source: &[u8]) -> NodeTreatment;

    /// Kind used in the IR and the hash. `kind` is the node's own kind.
    fn canonical_kind(&self, kind: &'static str) -> &'static str {
        kind
    }

    /// Canonical kind and label of a node whose treatment is `Atomic`.
    /// `kind` is the node's own kind; `raw` its text within `source`.
    fn atomic_leaf(
        &self,
        node: &Node<'_>,
        kind: &'static str,
        raw: &str,
        source: &[u8],
    ) -> AtomicLeaf;

    /// Canonical label of an ordinary leaf token.
    fn leaf_label(&self, _node: &Node<'_>, raw: &str) -> String {
        raw.to_string()
    }

    fn synthetic_wrap(&self, _node: &Node<'_>, _field: Option<&str>) -> Option<SyntheticWrap> {
        None
    }

    fn unordered_children(&self, _kind: &str) -> Unordered {
        Unordered::No
    }

    /// True for a node that annotates the next sibling, such as a Rust
    /// `#[derive(Debug)]`. The IR builder wraps a run of such nodes and the
    /// node after them in one [`ATTRIBUTED_ITEM`] node, so the attributes
    /// belong to what they annotate (like a Python decorated definition).
    fn is_attribute(&self, _kind: &str) -> bool {
        false
    }

    fn classify_role(&self, node: &Node<'_>) -> SemanticRole;

    // --- Called on the finished IR ---

    fn extract_definitions(&self, arena: &AstArena) -> Vec<SymbolDef>;
    fn extract_references(&self, arena: &AstArena, defs: &[SymbolDef]) -> Vec<SymbolReference>;
    fn entry_point_hints(&self, arena: &AstArena, defs: &[SymbolDef]) -> Vec<EntryPointHint>;
}

/// The adapter for a language.
pub fn adapter_for(language: LanguageId) -> &'static dyn LanguageAdapter {
    match language {
        LanguageId::TypeScript => &ecmascript::TYPESCRIPT,
        LanguageId::Tsx => &ecmascript::TSX,
        LanguageId::JavaScript => &ecmascript::JAVASCRIPT,
        LanguageId::Python => &python::PYTHON,
        LanguageId::Go => &go::GO,
        LanguageId::Rust => &rust::RUST,
    }
}

/// Kind of the synthetic node that holds attributes and the node they
/// annotate (see [`LanguageAdapter::is_attribute`]).
pub const ATTRIBUTED_ITEM: &str = "attributed_item";

/// Maps every node to the innermost definition that contains it.
pub(crate) struct Owners<'a> {
    owner: Vec<Option<usize>>,
    defs: &'a [SymbolDef],
}

impl<'a> Owners<'a> {
    pub(crate) fn new(arena: &AstArena, defs: &'a [SymbolDef]) -> Self {
        let mut owner = vec![None; arena.len()];
        let mut order: Vec<usize> = (0..defs.len()).collect();
        // Pre-order: nested definitions come later and overwrite their range.
        order.sort_by_key(|&i| defs[i].node);
        for i in order {
            for id in arena.subtree_range(defs[i].node) {
                owner[id as usize] = Some(i);
            }
        }
        Self { owner, defs }
    }

    /// Qualified name of the innermost definition containing `id`.
    pub(crate) fn name(&self, id: NodeId) -> String {
        match self.owner[id as usize] {
            Some(i) => self.defs[i].qualified_name.clone(),
            None => MODULE_SYMBOL.to_string(),
        }
    }
}

/// Joins a scope path and a name into a qualified name.
pub(crate) fn qualify(scope: &[String], name: &str) -> String {
    if scope.is_empty() {
        name.to_string()
    } else {
        format!("{}.{name}", scope.join("."))
    }
}

/// Makes qualified names unique within a file: later duplicates get `#2`,
/// `#3`... in source order.
pub(crate) fn disambiguate(defs: &mut [SymbolDef]) {
    let mut seen: std::collections::HashMap<String, u32> = std::collections::HashMap::new();
    for def in defs.iter_mut() {
        let count = seen.entry(def.qualified_name.clone()).or_insert(0);
        *count += 1;
        if *count > 1 {
            def.qualified_name = format!("{}#{count}", def.qualified_name);
        }
    }
}

/// Hash of a type: of the type inside a TS `type_annotation` (whose `:`
/// differs between positions), else of the node itself.
pub(crate) fn type_hash(arena: &AstArena, id: NodeId) -> Hash32 {
    let inner = if arena.kind(id) == "type_annotation" {
        arena.named_children(id).next().unwrap_or(id)
    } else {
        id
    };
    arena.node(inner).subtree_hash
}

/// Source text of a node with formatting removed: whitespace is dropped,
/// except one space between two word characters (`keyof T`, `typeof x`).
pub(crate) fn compact_text(arena: &AstArena, id: NodeId) -> String {
    let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    let mut out = String::new();
    let mut pending_space = false;
    for c in arena.text(id).chars() {
        if c.is_whitespace() {
            pending_space = true;
            continue;
        }
        if pending_space && is_word(c) && out.chars().next_back().is_some_and(is_word) {
            out.push(' ');
        }
        pending_space = false;
        out.push(c);
    }
    out
}
