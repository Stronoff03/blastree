//! Core IR types (SPEC §5.1).

use std::{ops::Range, sync::Arc};

use serde::{Deserialize, Serialize};

/// Index of a node in [`AstArena::nodes`].
pub type NodeId = u32;

/// A Blake3 digest.
pub type Hash32 = [u8; 32];

/// A source range. Lines are 1-based, columns are 0-based byte offsets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Span {
    pub start_byte: u32,
    pub end_byte: u32,
    pub start_line: u32,
    pub start_col: u32,
    pub end_line: u32,
    pub end_col: u32,
}

impl Span {
    pub(crate) fn of(node: &tree_sitter::Node) -> Self {
        let start = node.start_position();
        let end = node.end_position();
        Self {
            start_byte: to_u32(node.start_byte()),
            end_byte: to_u32(node.end_byte()),
            start_line: to_u32(start.row + 1),
            start_col: to_u32(start.column),
            end_line: to_u32(end.row + 1),
            end_col: to_u32(end.column),
        }
    }

    /// Byte range of the span.
    pub fn byte_range(&self) -> Range<usize> {
        self.start_byte as usize..self.end_byte as usize
    }
}

pub(crate) fn to_u32(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

/// Languages with a tree-sitter grammar (SPEC §6.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LanguageId {
    TypeScript,
    Tsx,
    JavaScript,
    Python,
    Go,
    Rust,
}

impl LanguageId {
    /// Stable lowercase name, used in reports.
    pub fn name(self) -> &'static str {
        match self {
            Self::TypeScript => "typescript",
            Self::Tsx => "tsx",
            Self::JavaScript => "javascript",
            Self::Python => "python",
            Self::Go => "go",
            Self::Rust => "rust",
        }
    }

    /// True for TypeScript, TSX and JavaScript, which share node kinds.
    pub fn is_ecmascript(self) -> bool {
        matches!(self, Self::TypeScript | Self::Tsx | Self::JavaScript)
    }
}

/// Language-independent role of a node (SPEC §5.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SemanticRole {
    Module,
    FunctionDef,
    MethodDef,
    ClassOrStructDef,
    InterfaceOrTraitDef,
    TypeAliasDef,
    ImportDecl,
    ExportDecl,
    CallExpr,
    ControlFlow,
    ReturnOrThrow,
    Literal,
    TypeAnnotation,
    Other,
}

/// One node of the canonical IR.
#[derive(Debug, Clone)]
pub struct IrNode {
    pub parent: Option<NodeId>,
    /// Children that take part in the hash, in source order.
    pub children: Vec<NodeId>,
    /// Canonical kind (the tree-sitter kind or its alias).
    pub kind: &'static str,
    /// Tree-sitter field name of this node in its parent.
    pub field: Option<&'static str>,
    /// False for anonymous tokens such as `+` or `async`.
    pub is_named: bool,
    pub role: SemanticRole,
    /// Canonical token, only for leaves and atomic literals.
    pub label: Option<String>,
    pub subtree_hash: Hash32,
    /// 1 for leaves.
    pub height: u32,
    /// Number of nodes in the subtree, including this one.
    pub size: u32,
    pub span: Span,
}

/// Kind of hash-excluded source text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TriviaKind {
    Comment,
    Docstring,
}

/// Comment or docstring, kept outside the hashed tree (SPEC §6.2a).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trivia {
    pub kind: TriviaKind,
    pub span: Span,
}

/// The canonical IR of one file.
///
/// Nodes are stored in pre-order, so the subtree of a node `id` occupies the
/// contiguous index range `id..id + size`.
#[derive(Debug, Clone)]
pub struct AstArena {
    /// Repository-relative path with `/` separators.
    pub file_path: String,
    pub language: LanguageId,
    pub source: Arc<str>,
    pub root: NodeId,
    pub nodes: Vec<IrNode>,
    pub trivia: Vec<Trivia>,
    /// Spans of tree-sitter `ERROR` and `MISSING` nodes.
    pub parse_errors: Vec<Span>,
}

impl AstArena {
    pub fn node(&self, id: NodeId) -> &IrNode {
        &self.nodes[id as usize]
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    pub fn kind(&self, id: NodeId) -> &'static str {
        self.node(id).kind
    }

    pub fn children(&self, id: NodeId) -> &[NodeId] {
        &self.node(id).children
    }

    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        self.node(id).parent
    }

    /// First child with the given field name.
    pub fn child_by_field(&self, id: NodeId, field: &str) -> Option<NodeId> {
        self.children(id)
            .iter()
            .copied()
            .find(|&c| self.node(c).field == Some(field))
    }

    /// All children with the given field name.
    pub fn children_by_field<'a>(
        &'a self,
        id: NodeId,
        field: &'a str,
    ) -> impl Iterator<Item = NodeId> + 'a {
        self.children(id)
            .iter()
            .copied()
            .filter(move |&c| self.node(c).field == Some(field))
    }

    /// Named children (anonymous tokens skipped).
    pub fn named_children(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        self.children(id)
            .iter()
            .copied()
            .filter(|&c| self.node(c).is_named)
    }

    /// True if a direct child is the anonymous token `token`.
    pub fn has_token(&self, id: NodeId, token: &str) -> bool {
        self.children(id)
            .iter()
            .any(|&c| !self.node(c).is_named && self.node(c).kind == token)
    }

    /// Raw source text of the node.
    pub fn text(&self, id: NodeId) -> &str {
        self.source
            .get(self.node(id).span.byte_range())
            .unwrap_or_default()
    }

    pub fn label(&self, id: NodeId) -> Option<&str> {
        self.node(id).label.as_deref()
    }

    /// Index range of the subtree rooted at `id` (see the type docs).
    pub fn subtree_range(&self, id: NodeId) -> Range<NodeId> {
        id..id + self.node(id).size
    }

    /// True if `ancestor` is `id` or one of its ancestors.
    pub fn contains(&self, ancestor: NodeId, id: NodeId) -> bool {
        self.subtree_range(ancestor).contains(&id)
    }

    /// Canonical, formatting-independent text: the leaf labels of the subtree
    /// joined by single spaces.
    pub fn canonical_text(&self, id: NodeId) -> String {
        let mut out = String::new();
        for i in self.subtree_range(id) {
            let node = self.node(i);
            if node.children.is_empty()
                && let Some(label) = &node.label
            {
                if !out.is_empty() {
                    out.push(' ');
                }
                out.push_str(label);
            }
        }
        out
    }

    /// Multi-line debug rendering of the IR, one node per line.
    pub fn render(&self) -> String {
        let mut out = String::new();
        self.render_node(self.root, 0, &mut out);
        out
    }

    fn render_node(&self, id: NodeId, depth: usize, out: &mut String) {
        let node = self.node(id);
        out.push_str(&"  ".repeat(depth));
        if let Some(field) = node.field {
            out.push_str(field);
            out.push_str(": ");
        }
        if node.is_named {
            out.push_str(node.kind);
        } else {
            out.push_str(&format!("{:?}", node.kind));
        }
        if let Some(label) = &node.label
            && node.is_named
        {
            out.push_str(&format!(" `{label}`"));
        }
        out.push_str(&format!(" [L{}]\n", node.span.start_line));
        for &child in &node.children {
            self.render_node(child, depth + 1, out);
        }
    }
}
