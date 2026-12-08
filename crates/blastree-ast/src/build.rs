//! Builds the canonical IR from a tree-sitter tree (SPEC §6.2, §6.3).

use std::sync::{Arc, OnceLock};

use tree_sitter::{Node, Parser};

use crate::{
    hash::{internal_hash, leaf_hash},
    lang::{ATTRIBUTED_ITEM, LanguageAdapter, NodeTreatment, Unordered},
    parse::{ParseError, ParseOptions},
    types::{
        AstArena, Hash32, IrNode, LanguageId, NodeId, SemanticRole, Span, Trivia, TriviaKind,
        to_u32,
    },
};

/// `'static` copies of a grammar's node kind and field names.
///
/// Tree-sitter 0.27 ties these strings to the tree's lifetime, but the IR keeps
/// them as `&'static str`. Each table is built once per grammar and process;
/// grammars have a few hundred names, so the memory is small and bounded.
struct GrammarNames {
    kinds: Vec<&'static str>,
    fields: Vec<&'static str>,
}

impl GrammarNames {
    fn new(language: &tree_sitter::Language) -> Self {
        let leak = |s: &str| -> &'static str { Box::leak(s.to_owned().into_boxed_str()) };
        let kinds = (0..language.node_kind_count())
            .map(|id| leak(language.node_kind_for_id(id as u16).unwrap_or_default()))
            .collect();
        let fields = (0..=language.field_count())
            .map(|id| leak(language.field_name_for_id(id as u16).unwrap_or_default()))
            .collect();
        Self { kinds, fields }
    }

    fn kind(&self, node: &Node<'_>) -> &'static str {
        self.kinds
            .get(usize::from(node.kind_id()))
            .copied()
            .unwrap_or_default()
    }

    fn field(&self, id: Option<std::num::NonZeroU16>) -> Option<&'static str> {
        id.and_then(|id| self.fields.get(usize::from(id.get())).copied())
    }
}

fn grammar_names(adapter: &dyn LanguageAdapter) -> &'static GrammarNames {
    static TABLES: [OnceLock<GrammarNames>; 6] = [
        OnceLock::new(),
        OnceLock::new(),
        OnceLock::new(),
        OnceLock::new(),
        OnceLock::new(),
        OnceLock::new(),
    ];
    let slot = match adapter.language() {
        LanguageId::TypeScript => 0,
        LanguageId::Tsx => 1,
        LanguageId::JavaScript => 2,
        LanguageId::Python => 3,
        LanguageId::Go => 4,
        LanguageId::Rust => 5,
    };
    TABLES[slot].get_or_init(|| GrammarNames::new(&adapter.tree_sitter_language()))
}

struct Pending<'t> {
    node: Node<'t>,
    parent: Option<NodeId>,
    field: Option<&'static str>,
    depth: usize,
    /// Attributes and comments before `node` that the IR builder groups
    /// with it under an [`ATTRIBUTED_ITEM`] node.
    prefix: Vec<(Node<'t>, Option<&'static str>)>,
}

pub(crate) fn build_arena(
    adapter: &dyn LanguageAdapter,
    file_path: &str,
    source: &str,
    options: &ParseOptions,
) -> Result<AstArena, ParseError> {
    let mut parser = Parser::new();
    parser
        .set_language(&adapter.tree_sitter_language())
        .map_err(|_| ParseError::Parser)?;
    let tree = parser.parse(source, None).ok_or(ParseError::Parser)?;
    let bytes = source.as_bytes();
    let names = grammar_names(adapter);

    let mut nodes: Vec<IrNode> = Vec::new();
    let mut trivia = Vec::new();
    let mut parse_errors = Vec::new();
    let mut stack = vec![Pending {
        node: tree.root_node(),
        parent: None,
        field: None,
        depth: 0,
        prefix: Vec::new(),
    }];

    while let Some(Pending {
        node,
        mut parent,
        mut field,
        mut depth,
        prefix,
    }) = stack.pop()
    {
        if let Some(&(first, _)) = prefix.first() {
            let mut span = Span::of(&node);
            let start = Span::of(&first);
            (span.start_byte, span.start_line, span.start_col) =
                (start.start_byte, start.start_line, start.start_col);
            let id = push_node(&mut nodes, parent, ATTRIBUTED_ITEM, field, true, None, span);
            depth += 1;
            // The attributes first, then the item, in source order.
            stack.push(Pending {
                node,
                parent: Some(id),
                field,
                depth,
                prefix: Vec::new(),
            });
            stack.extend(prefix.into_iter().rev().map(|(n, f)| Pending {
                node: n,
                parent: Some(id),
                field: f,
                depth,
                prefix: Vec::new(),
            }));
            continue;
        }
        if node.is_error() || node.is_missing() {
            parse_errors.push(Span::of(&node));
        }
        let treatment = adapter.treatment(&node, bytes);
        match treatment {
            NodeTreatment::Drop => continue,
            NodeTreatment::Trivia(kind) => {
                trivia.push(Trivia {
                    kind,
                    span: Span::of(&node),
                });
                continue;
            }
            NodeTreatment::Unwrap => {
                if let Some(inner) = unwrap_target(&node, &mut trivia) {
                    stack.push(Pending {
                        node: inner,
                        parent,
                        field,
                        depth,
                        prefix: Vec::new(),
                    });
                    continue;
                }
            }
            NodeTreatment::UnwrapField(name) => {
                if let Some(inner) = node.child_by_field_name(name) {
                    let mut cursor = node.walk();
                    trivia.extend(
                        node.named_children(&mut cursor)
                            .filter(|c| c.is_extra())
                            .map(|c| Trivia {
                                kind: TriviaKind::Comment,
                                span: Span::of(&c),
                            }),
                    );
                    stack.push(Pending {
                        node: inner,
                        parent,
                        field,
                        depth,
                        prefix: Vec::new(),
                    });
                    continue;
                }
            }
            NodeTreatment::Keep | NodeTreatment::Atomic => {}
        }
        if depth > options.max_depth {
            return Err(ParseError::TooDeep {
                limit: options.max_depth,
            });
        }

        let span = Span::of(&node);
        if let Some(wrap) = adapter.synthetic_wrap(&node, field) {
            for &(kind, layer_field) in wrap.layers {
                let id = push_node(&mut nodes, parent, kind, layer_field, true, None, span);
                parent = Some(id);
            }
            field = wrap.inner_field;
        }

        let raw = node.utf8_text(bytes).unwrap_or_default();
        let own_kind = names.kind(&node);
        let (kind, label, descend) = if treatment == NodeTreatment::Atomic {
            let leaf = adapter.atomic_leaf(&node, own_kind, raw, bytes);
            (leaf.kind, Some(leaf.label), false)
        } else if node.child_count() == 0 {
            (
                adapter.canonical_kind(own_kind),
                Some(adapter.leaf_label(&node, raw)),
                false,
            )
        } else {
            (adapter.canonical_kind(own_kind), None, true)
        };
        let id = push_node(
            &mut nodes,
            parent,
            kind,
            field,
            node.is_named(),
            label,
            span,
        );
        nodes[id as usize].role = adapter.classify_role(&node);
        if nodes.len() > options.max_nodes {
            return Err(ParseError::NodeLimit {
                limit: options.max_nodes,
            });
        }

        if descend {
            let mut children = Vec::with_capacity(node.child_count() as usize);
            let mut cursor = node.walk();
            if cursor.goto_first_child() {
                loop {
                    children.push(Pending {
                        node: cursor.node(),
                        parent: Some(id),
                        field: names.field(cursor.field_id()),
                        depth: depth + 1,
                        prefix: Vec::new(),
                    });
                    if !cursor.goto_next_sibling() {
                        break;
                    }
                }
            }
            let children = group_attributes(adapter, children);
            // The stack is LIFO: push in reverse so children are built in order.
            stack.extend(children.into_iter().rev());
        }
    }

    compute_hashes(adapter, &mut nodes);
    trivia.sort_by_key(|t| t.span.start_byte);
    parse_errors.sort_by_key(|s| s.start_byte);

    Ok(AstArena {
        file_path: file_path.to_string(),
        language: adapter.language(),
        source: Arc::from(source),
        root: 0,
        nodes,
        trivia,
        parse_errors,
    })
}

/// Moves each run of attributes (and the comments among them) into the
/// `prefix` of the named node that follows the run. A run with nothing
/// after it stays as it is.
fn group_attributes<'t>(
    adapter: &dyn LanguageAdapter,
    children: Vec<Pending<'t>>,
) -> Vec<Pending<'t>> {
    if !children.iter().any(|c| adapter.is_attribute(c.node.kind())) {
        return children;
    }
    let mut out: Vec<Pending<'t>> = Vec::with_capacity(children.len());
    let mut run: Vec<Pending<'t>> = Vec::new();
    for child in children {
        let kind = child.node.kind();
        let is_attribute = adapter.is_attribute(kind);
        if is_attribute || (!run.is_empty() && child.node.is_extra()) {
            run.push(child);
            continue;
        }
        if !run.is_empty() && child.node.is_named() {
            let mut child = child;
            child.prefix = run.drain(..).map(|p| (p.node, p.field)).collect();
            out.push(child);
            continue;
        }
        out.append(&mut run);
        out.push(child);
    }
    out.append(&mut run);
    out
}

fn push_node(
    nodes: &mut Vec<IrNode>,
    parent: Option<NodeId>,
    kind: &'static str,
    field: Option<&'static str>,
    is_named: bool,
    label: Option<String>,
    span: Span,
) -> NodeId {
    let id = to_u32(nodes.len());
    if let Some(p) = parent {
        nodes[p as usize].children.push(id);
    }
    nodes.push(IrNode {
        parent,
        children: Vec::new(),
        kind,
        field,
        is_named,
        role: SemanticRole::Other,
        label,
        subtree_hash: [0; 32],
        height: 1,
        size: 1,
        span,
    });
    id
}

/// The only non-comment named child of a grouping node, if there is exactly
/// one. Comments inside the parentheses are recorded as trivia.
fn unwrap_target<'t>(node: &Node<'t>, trivia: &mut Vec<Trivia>) -> Option<Node<'t>> {
    let mut inner = None;
    let mut comments = Vec::new();
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        if child.is_extra() {
            comments.push(Trivia {
                kind: TriviaKind::Comment,
                span: Span::of(&child),
            });
        } else if inner.replace(child).is_some() {
            return None;
        }
    }
    let inner = inner?;
    trivia.extend(comments);
    Some(inner)
}

/// Bottom-up pass: children always have larger ids than their parent because
/// nodes are stored in pre-order.
fn compute_hashes(adapter: &dyn LanguageAdapter, nodes: &mut [IrNode]) {
    for index in (0..nodes.len()).rev() {
        let node = &nodes[index];
        if node.children.is_empty() {
            let hash = leaf_hash(node.kind, node.label.as_deref().unwrap_or(""));
            let node = &mut nodes[index];
            node.subtree_hash = hash;
            node.height = 1;
            node.size = 1;
            continue;
        }
        let mut hashes: Vec<Hash32> = node
            .children
            .iter()
            .map(|&c| nodes[c as usize].subtree_hash)
            .collect();
        match adapter.unordered_children(node.kind) {
            Unordered::No => {}
            Unordered::All => hashes.sort_unstable(),
            Unordered::Field(field) => {
                let positions: Vec<usize> = node
                    .children
                    .iter()
                    .enumerate()
                    .filter(|&(_, &c)| nodes[c as usize].field == Some(field))
                    .map(|(i, _)| i)
                    .collect();
                let mut subset: Vec<Hash32> = positions.iter().map(|&i| hashes[i]).collect();
                subset.sort_unstable();
                for (&i, h) in positions.iter().zip(subset) {
                    hashes[i] = h;
                }
            }
        }
        let height = 1 + node
            .children
            .iter()
            .map(|&c| nodes[c as usize].height)
            .max()
            .unwrap_or(0);
        let size = 1 + node
            .children
            .iter()
            .map(|&c| nodes[c as usize].size)
            .sum::<u32>();
        let hash = internal_hash(node.kind, &hashes);
        let node = &mut nodes[index];
        node.subtree_hash = hash;
        node.height = height;
        node.size = size;
    }
}
