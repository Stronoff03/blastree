//! Rust adapter.

use std::collections::HashMap;

use tree_sitter::Node;

use super::{
    ATTRIBUTED_ITEM, AtomicLeaf, LanguageAdapter, NodeTreatment, Owners, Unordered, compact_text,
    disambiguate, qualify, type_hash,
};
use crate::{
    canon,
    symbols::{
        EntryPointHint, EntryPointKind, ImportedName, MODULE_SYMBOL, Param, ParamKind,
        ReferenceKind, Signature, SymbolDef, SymbolReference,
    },
    types::{AstArena, LanguageId, NodeId, SemanticRole, TriviaKind},
};

pub(crate) struct RustAdapter;

pub(crate) static RUST: RustAdapter = RustAdapter;

const DELIMITERS: &[&str] = &[",", ";", "(", ")", "[", "]", "{", "}"];

/// Nodes that hold the raw tokens of a macro call or definition. Their
/// delimiters and separators are kept: `vec![0; n]` is not `vec![0, n]`.
const TOKEN_TREES: &[&str] = &[
    "token_tree",
    "token_tree_pattern",
    "token_repetition",
    "token_repetition_pattern",
];

/// Attribute macros of actix-web and Rocket that route an HTTP method:
/// `#[get("/users")]`.
const ROUTE_ATTRIBUTES: &[&str] = &[
    "get", "post", "put", "patch", "delete", "head", "options", "route",
];

/// axum's method routers: `.route("/users", get(list).post(create))`.
const ROUTE_HANDLERS: &[&str] = &[
    "get", "post", "put", "patch", "delete", "head", "options", "any",
];

/// Nodes whose `type` field is a type annotation.
const TYPED_KINDS: &[&str] = &[
    "parameter",
    "let_declaration",
    "field_declaration",
    "const_item",
    "static_item",
    "closure_parameters",
];
const FUNCTION_KINDS: &[&str] = &[
    "function_item",
    "function_signature_item",
    "closure_expression",
    "function_type",
];

impl LanguageAdapter for RustAdapter {
    fn language(&self) -> LanguageId {
        LanguageId::Rust
    }

    fn tree_sitter_language(&self) -> tree_sitter::Language {
        tree_sitter_rust::LANGUAGE.into()
    }

    fn treatment(&self, node: &Node<'_>, _source: &[u8]) -> NodeTreatment {
        let kind = node.kind();
        if matches!(kind, "line_comment" | "block_comment") {
            return NodeTreatment::Trivia(TriviaKind::Comment);
        }
        if !node.is_named() {
            let in_token_tree = node
                .parent()
                .is_some_and(|p| TOKEN_TREES.contains(&p.kind()));
            if in_token_tree {
                // A trailing comma before the closing delimiter is optional.
                let trailing = kind == ","
                    && node
                        .next_sibling()
                        .is_some_and(|n| matches!(n.kind(), ")" | "]" | "}"));
                return if trailing {
                    NodeTreatment::Drop
                } else {
                    NodeTreatment::Keep
                };
            }
            return if DELIMITERS.contains(&kind) {
                NodeTreatment::Drop
            } else {
                NodeTreatment::Keep
            };
        }
        match kind {
            "string_literal" | "raw_string_literal" | "char_literal" | "integer_literal"
            | "float_literal" => NodeTreatment::Atomic,
            // `pub`, `pub(crate)`: one leaf, so that a narrowed visibility is
            // an update and `pub` tokens are not matched across items.
            "visibility_modifier" => NodeTreatment::Atomic,
            // `(self.f)()` calls a field; `self.f()` calls a method.
            "parenthesized_expression" if !is_called(node) => NodeTreatment::Unwrap,
            // A stray `;`, as in `match x { ... };`.
            "empty_statement" => NodeTreatment::Drop,
            // rustfmt ends a `return` at the end of a block with `;`; it
            // diverges either way.
            "expression_statement" if ends_flow(node) => NodeTreatment::Unwrap,
            _ => NodeTreatment::Keep,
        }
    }

    fn atomic_leaf(
        &self,
        _node: &Node<'_>,
        kind: &'static str,
        raw: &str,
        _source: &[u8],
    ) -> AtomicLeaf {
        match kind {
            "string_literal" | "raw_string_literal" => AtomicLeaf {
                kind: "string",
                label: canon::rust_string(raw).unwrap_or_else(|| raw.to_string()),
            },
            "char_literal" => AtomicLeaf {
                kind: "char",
                label: canon::rust_char(raw).unwrap_or_else(|| raw.to_string()),
            },
            "visibility_modifier" => AtomicLeaf {
                kind,
                label: visibility_label(raw),
            },
            _ => AtomicLeaf {
                kind: "number",
                label: canon::rust_number(kind, raw),
            },
        }
    }

    fn unordered_children(&self, kind: &str) -> Unordered {
        match kind {
            // rustfmt sorts the names inside `use a::{c, b}`; their order
            // never matters.
            "use_list" => Unordered::All,
            _ => Unordered::No,
        }
    }

    fn is_attribute(&self, kind: &str) -> bool {
        kind == "attribute_item"
    }

    fn classify_role(&self, node: &Node<'_>) -> SemanticRole {
        match node.kind() {
            "source_file" => SemanticRole::Module,
            "function_item" if in_impl_or_trait(node) => SemanticRole::MethodDef,
            "function_item" | "closure_expression" => SemanticRole::FunctionDef,
            "function_signature_item" => SemanticRole::MethodDef,
            "struct_item" | "union_item" | "enum_item" => SemanticRole::ClassOrStructDef,
            "trait_item" => SemanticRole::InterfaceOrTraitDef,
            "type_item" => SemanticRole::TypeAliasDef,
            "use_declaration" if has_pub(node) => SemanticRole::ExportDecl,
            "use_declaration" | "extern_crate_declaration" => SemanticRole::ImportDecl,
            "call_expression" | "macro_invocation" => SemanticRole::CallExpr,
            "if_expression"
            | "while_expression"
            | "loop_expression"
            | "for_expression"
            | "match_expression"
            | "match_arm"
            | "break_expression"
            | "continue_expression" => SemanticRole::ControlFlow,
            "return_expression" => SemanticRole::ReturnOrThrow,
            "string_literal" | "raw_string_literal" | "char_literal" | "integer_literal"
            | "float_literal" | "boolean_literal" => SemanticRole::Literal,
            _ if is_type_annotation(node) => SemanticRole::TypeAnnotation,
            _ => SemanticRole::Other,
        }
    }

    fn extract_definitions(&self, arena: &AstArena) -> Vec<SymbolDef> {
        let mut types = HashMap::new();
        collect_type_visibility(arena, arena.root, &mut types);
        let mut defs = Vec::new();
        let scope = Scope {
            path: Vec::new(),
            public: true,
        };
        walk_items(arena, arena.root, &scope, &types, &mut defs);
        disambiguate(&mut defs);
        defs
    }

    fn extract_references(&self, arena: &AstArena, defs: &[SymbolDef]) -> Vec<SymbolReference> {
        let owners = Owners::new(arena, defs);
        let mut out = Vec::new();
        for id in 0..arena.len() as NodeId {
            collect_references(arena, id, &owners, defs, &mut out);
        }
        out
    }

    fn entry_point_hints(&self, arena: &AstArena, defs: &[SymbolDef]) -> Vec<EntryPointHint> {
        let owners = Owners::new(arena, defs);
        let mut hints = Vec::new();
        for def in defs {
            if def.qualified_name == "main" && def.role == SemanticRole::FunctionDef {
                hints.push(EntryPointHint {
                    kind: EntryPointKind::Main,
                    symbol: def.qualified_name.clone(),
                    line: def.span.start_line,
                    evidence: "fn main".to_string(),
                });
            }
            if let Some(evidence) = route_attribute(arena, def.node) {
                hints.push(EntryPointHint {
                    kind: EntryPointKind::HttpRoute,
                    symbol: def.qualified_name.clone(),
                    line: def.span.start_line,
                    evidence,
                });
            }
        }
        for id in 0..arena.len() as NodeId {
            if arena.kind(id) == "call_expression" {
                axum_route(arena, id, &owners, &mut hints);
            }
        }
        hints.sort_by(|a, b| (a.line, &a.symbol).cmp(&(b.line, &b.symbol)));
        hints
    }
}

/// `(self.f)(x)`: the parentheses make a field call out of a method call.
fn is_called(node: &Node<'_>) -> bool {
    node.parent().is_some_and(|p| {
        p.kind() == "call_expression" && p.child_by_field_name("function") == Some(*node)
    })
}

/// `return x;`, `break;` or `continue;`: the `;` changes nothing, since the
/// expression never produces a value.
fn ends_flow(statement: &Node<'_>) -> bool {
    statement.named_child(0).is_some_and(|c| {
        matches!(
            c.kind(),
            "return_expression" | "break_expression" | "continue_expression"
        )
    })
}

/// A function in an `impl` or `trait` body.
fn in_impl_or_trait(node: &Node<'_>) -> bool {
    node.parent()
        .filter(|p| p.kind() == "declaration_list")
        .and_then(|p| p.parent())
        .is_some_and(|g| matches!(g.kind(), "impl_item" | "trait_item"))
}

fn has_pub(node: &Node<'_>) -> bool {
    let mut cursor = node.walk();
    node.named_children(&mut cursor)
        .any(|c| c.kind() == "visibility_modifier" && c.named_child_count() == 0)
}

/// The type of a parameter, variable, field or constant, or a function's
/// return type.
fn is_type_annotation(node: &Node<'_>) -> bool {
    let Some(parent) = node.parent() else {
        return false;
    };
    let is_field = |name: &str| parent.child_by_field_name(name) == Some(*node);
    (TYPED_KINDS.contains(&parent.kind()) && is_field("type"))
        || (FUNCTION_KINDS.contains(&parent.kind()) && is_field("return_type"))
}

// ---------------------------------------------------------------------------
// Visibility
// ---------------------------------------------------------------------------

/// The item node of a definition node: the node itself, or the annotated
/// node of an attributed item.
pub(crate) fn item_of(arena: &AstArena, id: NodeId) -> NodeId {
    if arena.kind(id) == ATTRIBUTED_ITEM {
        arena.children(id).last().copied().unwrap_or(id)
    } else {
        id
    }
}

/// `pub` without a restriction: `pub(crate)`, `pub(super)` and
/// `pub(in path)` keep an item inside its crate.
pub(crate) fn is_pub(arena: &AstArena, item: NodeId) -> bool {
    arena
        .children(item)
        .iter()
        .any(|&c| arena.kind(c) == "visibility_modifier" && arena.label(c) == Some("pub"))
}

/// Canonical text of a visibility: `pub ( in crate :: a )` is
/// `pub(in crate::a)`.
fn visibility_label(raw: &str) -> String {
    let words = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    words
        .replace("( ", "(")
        .replace(" )", ")")
        .replace(" (", "(")
        .replace(" ::", "::")
        .replace(":: ", "::")
}

/// The attributes of a definition node, as their compact text
/// (`derive(Debug)`, `non_exhaustive`).
pub(crate) fn attributes(arena: &AstArena, def_node: NodeId) -> Vec<String> {
    if arena.kind(def_node) != ATTRIBUTED_ITEM {
        return Vec::new();
    }
    arena
        .children(def_node)
        .iter()
        .filter(|&&c| arena.kind(c) == "attribute_item")
        .filter_map(|&c| arena.named_children(c).next())
        .map(|a| compact_text(arena, a))
        .collect()
}

/// Visibility of every struct, enum, union and trait of the file by name,
/// for the methods of their `impl` blocks.
fn collect_type_visibility(arena: &AstArena, container: NodeId, out: &mut HashMap<String, bool>) {
    for &child in arena.children(container) {
        let item = item_of(arena, child);
        match arena.kind(item) {
            "struct_item" | "enum_item" | "union_item" | "trait_item" | "type_item" => {
                if let Some(name) = name_of(arena, item) {
                    out.entry(name).or_insert_with(|| is_pub(arena, item));
                }
            }
            "mod_item" => {
                if let Some(body) = arena.child_by_field(item, "body") {
                    collect_type_visibility(arena, body, out);
                }
            }
            _ => {}
        }
    }
}

// ---------------------------------------------------------------------------
// Definitions
// ---------------------------------------------------------------------------

struct Scope {
    /// Names of the enclosing inline modules.
    path: Vec<String>,
    /// Every enclosing module is `pub`.
    public: bool,
}

fn name_of(arena: &AstArena, item: NodeId) -> Option<String> {
    arena
        .child_by_field(item, "name")
        .and_then(|n| arena.label(n))
        .map(str::to_string)
}

fn walk_items(
    arena: &AstArena,
    container: NodeId,
    scope: &Scope,
    types: &HashMap<String, bool>,
    defs: &mut Vec<SymbolDef>,
) {
    for &child in arena.children(container) {
        let item = item_of(arena, child);
        let Some(name) = name_of(arena, item).or_else(|| impl_name(arena, item)) else {
            continue;
        };
        let exported = scope.public && is_pub(arena, item);
        match arena.kind(item) {
            "function_item" => push_def(
                arena,
                defs,
                child,
                qualify(&scope.path, &name),
                name,
                SemanticRole::FunctionDef,
                exported,
                Some(signature(arena, item)),
            ),
            "macro_definition" => {
                let exported = attributes(arena, child).iter().any(|a| a == "macro_export");
                push_def(
                    arena,
                    defs,
                    child,
                    qualify(&scope.path, &name),
                    name,
                    SemanticRole::FunctionDef,
                    exported,
                    None,
                );
            }
            "struct_item" | "enum_item" | "union_item" => push_def(
                arena,
                defs,
                child,
                qualify(&scope.path, &name),
                name,
                SemanticRole::ClassOrStructDef,
                exported,
                None,
            ),
            "type_item" => push_def(
                arena,
                defs,
                child,
                qualify(&scope.path, &name),
                name,
                SemanticRole::TypeAliasDef,
                exported,
                None,
            ),
            "trait_item" => {
                let qualified = qualify(&scope.path, &name);
                push_def(
                    arena,
                    defs,
                    child,
                    qualified.clone(),
                    name,
                    SemanticRole::InterfaceOrTraitDef,
                    exported,
                    None,
                );
                // Every item of a public trait is public.
                if let Some(body) = arena.child_by_field(item, "body") {
                    push_methods(arena, body, &qualified, |_| exported, defs);
                }
            }
            "impl_item" => {
                let Some(body) = arena.child_by_field(item, "body") else {
                    continue;
                };
                let type_public = scope.public && types.get(&name).copied().unwrap_or(true);
                let is_trait_impl = arena.child_by_field(item, "trait").is_some();
                let owner = qualify(&scope.path, &name);
                // Trait methods are as visible as the type; inherent methods
                // need their own `pub` too.
                push_methods(
                    arena,
                    body,
                    &owner,
                    |method| type_public && (is_trait_impl || is_pub(arena, method)),
                    defs,
                );
            }
            "mod_item" => {
                if let Some(body) = arena.child_by_field(item, "body") {
                    let mut path = scope.path.clone();
                    path.push(name);
                    let inner = Scope {
                        path,
                        public: exported,
                    };
                    walk_items(arena, body, &inner, types, defs);
                }
            }
            _ => {}
        }
    }
}

/// The functions of an `impl` or `trait` body, as `Owner.method`.
fn push_methods(
    arena: &AstArena,
    body: NodeId,
    owner: &str,
    exported: impl Fn(NodeId) -> bool,
    defs: &mut Vec<SymbolDef>,
) {
    for &child in arena.children(body) {
        let item = item_of(arena, child);
        if !matches!(
            arena.kind(item),
            "function_item" | "function_signature_item"
        ) {
            continue;
        }
        let Some(name) = name_of(arena, item) else {
            continue;
        };
        push_def(
            arena,
            defs,
            child,
            format!("{owner}.{name}"),
            name,
            SemanticRole::MethodDef,
            exported(item),
            Some(signature(arena, item)),
        );
    }
}

/// The name an `impl` block's methods are qualified with: the implementing
/// type (`Client` for `impl<T> Store for Client<T>`).
fn impl_name(arena: &AstArena, item: NodeId) -> Option<String> {
    if arena.kind(item) != "impl_item" {
        return None;
    }
    type_name(arena, arena.child_by_field(item, "type")?).map(|(_, name)| name)
}

#[allow(clippy::too_many_arguments)]
fn push_def(
    arena: &AstArena,
    defs: &mut Vec<SymbolDef>,
    node: NodeId,
    qualified_name: String,
    name: String,
    role: SemanticRole,
    is_exported: bool,
    signature: Option<Signature>,
) {
    defs.push(SymbolDef {
        qualified_name,
        export_names: if is_exported {
            vec![name.clone()]
        } else {
            Vec::new()
        },
        name,
        role,
        node,
        is_exported,
        signature,
        span: arena.node(node).span,
    });
}

// ---------------------------------------------------------------------------
// Signatures
// ---------------------------------------------------------------------------

/// Rust has no optional or keyword arguments: every parameter is positional
/// and names never matter to callers. The receiver is a parameter named
/// `self` whose type is how it is taken (`&self`, `&mut self`, `self`).
fn signature(arena: &AstArena, function: NodeId) -> Signature {
    let mut params = Vec::new();
    if let Some(list) = arena.child_by_field(function, "parameters") {
        for p in arena.named_children(list) {
            match arena.kind(p) {
                "self_parameter" => {
                    let text = compact_text(arena, p);
                    // `mut self` only makes the local binding mutable.
                    let text = text.strip_prefix("mut ").unwrap_or(&text).to_string();
                    params.push(Param {
                        name: "self".to_string(),
                        kind: ParamKind::Positional,
                        optional: false,
                        type_text: Some(text),
                        type_hash: None,
                    });
                }
                "parameter" => {
                    let ty = arena.child_by_field(p, "type");
                    params.push(Param {
                        name: arena
                            .child_by_field(p, "pattern")
                            .map(|n| compact_text(arena, n))
                            .unwrap_or_default(),
                        kind: ParamKind::Positional,
                        optional: false,
                        type_text: ty.map(|t| compact_text(arena, t)),
                        type_hash: ty.map(|t| type_hash(arena, t)),
                    });
                }
                "variadic_parameter" => params.push(Param {
                    name: String::new(),
                    kind: ParamKind::Rest,
                    optional: false,
                    type_text: None,
                    type_hash: None,
                }),
                _ => {}
            }
        }
    }
    let result = arena.child_by_field(function, "return_type");
    let is_async = arena
        .children(function)
        .iter()
        .find(|&&c| arena.kind(c) == "function_modifiers")
        .is_some_and(|&m| arena.has_token(m, "async"));
    Signature {
        params,
        return_type: result.map(|r| compact_text(arena, r)),
        return_type_hash: result.map(|r| type_hash(arena, r)),
        is_async,
        is_generator: false,
    }
}

// ---------------------------------------------------------------------------
// References
// ---------------------------------------------------------------------------

fn collect_references(
    arena: &AstArena,
    id: NodeId,
    owners: &Owners<'_>,
    defs: &[SymbolDef],
    out: &mut Vec<SymbolReference>,
) {
    let mut push = |target: String, kind: ReferenceKind| {
        out.push(SymbolReference {
            from_symbol: owners.name(id),
            target,
            kind,
            span: arena.node(id).span,
        });
    };
    match arena.kind(id) {
        "use_declaration" => {
            let Some(argument) = arena.child_by_field(id, "argument") else {
                return;
            };
            let public = is_pub(arena, id);
            let mut imports = Vec::new();
            use_tree(arena, argument, "", &mut imports);
            for import in imports {
                let kind = match (public, import.imported) {
                    (true, imported) => ReferenceKind::ReExport {
                        module: import.module,
                        imported,
                        exported: import.local.clone(),
                    },
                    (false, imported) => ReferenceKind::Import {
                        module: import.module,
                        imported,
                        local: import.local.clone(),
                    },
                };
                push(import.target, kind);
            }
        }
        "extern_crate_declaration" => {
            let Some(name) = arena
                .child_by_field(id, "name")
                .and_then(|n| arena.label(n))
            else {
                return;
            };
            let local = arena
                .child_by_field(id, "alias")
                .and_then(|a| arena.label(a))
                .unwrap_or(name);
            push(
                "*".into(),
                ReferenceKind::Import {
                    module: name.to_string(),
                    imported: ImportedName::Namespace,
                    local: local.to_string(),
                },
            );
        }
        "call_expression" => {
            if let Some((qualifier, target)) = arena
                .child_by_field(id, "function")
                .and_then(|f| callee(arena, f))
            {
                push(target, ReferenceKind::Call { qualifier });
            }
        }
        "macro_invocation" => {
            if let Some((qualifier, target)) = arena
                .child_by_field(id, "macro")
                .and_then(|m| callee(arena, m))
            {
                push(target, ReferenceKind::Call { qualifier });
            }
        }
        // Inside a macro call the arguments are raw tokens: `name(` and
        // `path::name(` are taken to be calls, best effort.
        "token_tree" if arena.text(id).starts_with('(') => {
            if let Some((qualifier, target)) = token_call(arena, id) {
                push(target, ReferenceKind::Call { qualifier });
            }
        }
        // `Client { .. }` and `models::Client { .. }` construct a value.
        "struct_expression" => {
            if let Some((qualifier, target)) = arena
                .child_by_field(id, "name")
                .and_then(|t| type_name(arena, t))
                .filter(|(_, name)| name != "Self")
            {
                push(target, ReferenceKind::New { qualifier });
            }
        }
        // `impl Display for Client` and `trait Store: Send + Clone`: the
        // type takes the trait's methods, like a base class.
        "impl_item" => {
            let Some((_, trait_name)) = arena
                .child_by_field(id, "trait")
                .and_then(|t| type_name(arena, t))
            else {
                return;
            };
            let from = impl_name(arena, id)
                .filter(|name| defs.iter().any(|d| d.qualified_name == *name))
                .unwrap_or_else(|| MODULE_SYMBOL.to_string());
            out.push(SymbolReference {
                from_symbol: from,
                target: trait_name,
                kind: ReferenceKind::Extends,
                span: arena.node(id).span,
            });
        }
        "trait_bounds"
            if arena
                .parent(id)
                .is_some_and(|p| arena.kind(p) == "trait_item") =>
        {
            for bound in arena.named_children(id) {
                if let Some((_, name)) = type_name(arena, bound) {
                    push(name, ReferenceKind::Extends);
                }
            }
        }
        "identifier" if is_value_position(arena, id) => {
            if let Some(label) = arena.label(id) {
                push(label.to_string(), ReferenceKind::ValueRef);
            }
        }
        "type_identifier" if is_type_reference(arena, id) => {
            if let Some(label) = arena.label(id)
                && label != "Self"
                && !is_type_parameter(arena, id, label)
            {
                push(
                    label.to_string(),
                    ReferenceKind::TypeRef { qualifier: None },
                );
            }
        }
        "scoped_type_identifier" if is_type_reference(arena, id) => {
            let path = arena
                .child_by_field(id, "path")
                .map(|p| path_text(arena, p));
            let name = arena
                .child_by_field(id, "name")
                .and_then(|n| arena.label(n));
            if let (Some(path), Some(name)) = (path, name)
                && path != "Self"
            {
                push(
                    name.to_string(),
                    ReferenceKind::TypeRef {
                        qualifier: Some(path),
                    },
                );
            }
        }
        _ => {}
    }
}

/// One name a `use` declaration brings in.
struct UseItem {
    /// The module path the name comes from (`crate::models`), or the path
    /// of a whole module for a namespace import.
    module: String,
    imported: ImportedName,
    local: String,
    target: String,
}

/// Flattens a `use` tree: `a::{b, c::D as E, self, f::*}`.
fn use_tree(arena: &AstArena, id: NodeId, prefix: &str, out: &mut Vec<UseItem>) {
    let join = |rest: &str| {
        if prefix.is_empty() {
            rest.to_string()
        } else if rest.is_empty() {
            prefix.to_string()
        } else {
            format!("{prefix}::{rest}")
        }
    };
    match arena.kind(id) {
        "scoped_use_list" => {
            let base = arena
                .child_by_field(id, "path")
                .map(|p| join(&path_text(arena, p)))
                .unwrap_or_else(|| prefix.to_string());
            if let Some(list) = arena.child_by_field(id, "list") {
                for item in arena.named_children(list) {
                    use_tree(arena, item, &base, out);
                }
            }
        }
        "use_list" => {
            for item in arena.named_children(id) {
                use_tree(arena, item, prefix, out);
            }
        }
        "use_as_clause" => {
            let (Some(path), Some(alias)) = (
                arena.child_by_field(id, "path"),
                arena
                    .child_by_field(id, "alias")
                    .and_then(|a| arena.label(a)),
            ) else {
                return;
            };
            let mut items = Vec::new();
            use_tree(arena, path, prefix, &mut items);
            for mut item in items {
                if alias != "_" {
                    item.local = alias.to_string();
                } else {
                    // `use Trait as _`: brings the trait's methods only.
                    item.local = String::new();
                }
                out.push(item);
            }
        }
        "use_wildcard" => {
            let module = arena
                .named_children(id)
                .next()
                .map(|p| join(&path_text(arena, p)))
                .unwrap_or_else(|| prefix.to_string());
            out.push(UseItem {
                module,
                imported: ImportedName::Namespace,
                local: "*".into(),
                target: "*".into(),
            });
        }
        // `use a::b::{self}` imports the module `a::b` itself.
        "self" => {
            let local = prefix.rsplit("::").next().unwrap_or(prefix).to_string();
            out.push(UseItem {
                module: prefix.to_string(),
                imported: ImportedName::Namespace,
                local,
                target: "*".into(),
            });
        }
        "identifier" | "scoped_identifier" | "crate" | "super" => {
            let full = join(&path_text(arena, id));
            match full.rsplit_once("::") {
                Some((module, name)) => out.push(UseItem {
                    module: module.to_string(),
                    imported: ImportedName::Named(name.to_string()),
                    local: name.to_string(),
                    target: name.to_string(),
                }),
                // `use serde;`: a crate as a namespace.
                None => out.push(UseItem {
                    module: full.clone(),
                    imported: ImportedName::Namespace,
                    local: full,
                    target: "*".into(),
                }),
            }
        }
        _ => {}
    }
}

/// A path as written, with `::` separators and no whitespace or generics:
/// `crate::models`, `super::super::x`, `Vec::<u8>` as `Vec`.
fn path_text(arena: &AstArena, id: NodeId) -> String {
    match arena.kind(id) {
        "scoped_identifier" | "scoped_type_identifier" => {
            let path = arena
                .child_by_field(id, "path")
                .map(|p| path_text(arena, p));
            let name = arena
                .child_by_field(id, "name")
                .map(|n| path_text(arena, n))
                .unwrap_or_default();
            match path {
                Some(path) if !path.is_empty() => format!("{path}::{name}"),
                // `::std::x`: a path from the crate root of an external crate.
                _ => name,
            }
        }
        "generic_type" | "generic_type_with_turbofish" => arena
            .child_by_field(id, "type")
            .map(|t| path_text(arena, t))
            .unwrap_or_default(),
        "bracketed_type" => compact_text(arena, id),
        _ => arena
            .label(id)
            .map_or_else(|| compact_text(arena, id), str::to_string),
    }
}

/// `f`, `path::f`, `x.method` or `f::<T>` as (qualifier, name).
fn callee(arena: &AstArena, id: NodeId) -> Option<(Option<String>, String)> {
    match arena.kind(id) {
        "identifier" => Some((None, arena.label(id)?.to_string())),
        "scoped_identifier" => {
            let name = arena.label(arena.child_by_field(id, "name")?)?.to_string();
            let qualifier = arena
                .child_by_field(id, "path")
                .map(|p| path_text(arena, p))
                .filter(|p| !p.is_empty());
            Some((qualifier, name))
        }
        "field_expression" => {
            let field = arena.child_by_field(id, "field")?;
            let value = arena.child_by_field(id, "value")?;
            Some((
                Some(qualifier_text(arena, value)),
                arena.label(field)?.to_string(),
            ))
        }
        "generic_function" => callee(arena, arena.child_by_field(id, "function")?),
        _ => None,
    }
}

fn qualifier_text(arena: &AstArena, id: NodeId) -> String {
    match arena.kind(id) {
        "identifier" | "self" => arena.label(id).unwrap_or_default().to_string(),
        "field_expression" => {
            let value = arena
                .child_by_field(id, "value")
                .map(|v| qualifier_text(arena, v))
                .unwrap_or_default();
            let field = arena
                .child_by_field(id, "field")
                .and_then(|f| arena.label(f))
                .unwrap_or_default();
            format!("{value}.{field}")
        }
        "call_expression" => {
            let function = arena
                .child_by_field(id, "function")
                .map(|f| qualifier_text(arena, f))
                .unwrap_or_default();
            format!("{function}()")
        }
        "scoped_identifier" => path_text(arena, id),
        _ => compact_text(arena, id),
    }
}

/// `name(` or `a::b::name(` in the tokens of a macro call: the identifier
/// right before the parenthesized token tree `id`, with the path before it.
/// `x.name(` is a method call on an unknown value.
fn token_call(arena: &AstArena, id: NodeId) -> Option<(Option<String>, String)> {
    // Only in the arguments of a macro call: attribute arguments
    // (`#[derive(Debug)]`) and macro definitions are not code.
    let mut ancestor = arena.parent(id);
    while let Some(a) = ancestor {
        match arena.kind(a) {
            "macro_invocation" => break,
            k if TOKEN_TREES.contains(&k) => ancestor = arena.parent(a),
            _ => return None,
        }
    }
    let parent = arena.parent(id)?;
    let siblings = arena.children(parent);
    let index = siblings.iter().position(|&s| s == id)?;
    let name_node = *siblings.get(index.checked_sub(1)?)?;
    if arena.kind(name_node) != "identifier" {
        return None;
    }
    let name = arena.label(name_node)?.to_string();
    let mut path = Vec::new();
    let mut i = index - 1;
    while i >= 2 {
        let (sep, segment) = (siblings[i - 1], siblings[i - 2]);
        match (arena.kind(sep), arena.kind(segment)) {
            ("::", "identifier" | "crate" | "super" | "self") => {
                path.push(arena.text(segment).to_string());
                i -= 2;
            }
            (".", _) if path.is_empty() => {
                return Some((Some(arena.text(segment).to_string()), name));
            }
            _ => break,
        }
    }
    if path.is_empty() {
        // A macro argument `(` right after a keyword or punctuation only.
        return Some((None, name));
    }
    path.reverse();
    Some((Some(path.join("::")), name))
}

/// A named type as (path qualifier, name), seeing through references,
/// pointers and generics.
fn type_name(arena: &AstArena, id: NodeId) -> Option<(Option<String>, String)> {
    match arena.kind(id) {
        "type_identifier" | "identifier" => Some((None, arena.label(id)?.to_string())),
        "scoped_type_identifier" | "scoped_identifier" => {
            let name = arena.label(arena.child_by_field(id, "name")?)?.to_string();
            let path = arena
                .child_by_field(id, "path")
                .map(|p| path_text(arena, p))
                .filter(|p| !p.is_empty());
            Some((path, name))
        }
        "generic_type" | "generic_type_with_turbofish" => {
            type_name(arena, arena.child_by_field(id, "type")?)
        }
        "reference_type" | "pointer_type" => type_name(arena, arena.child_by_field(id, "type")?),
        _ => None,
    }
}

/// A name used as a value: a call argument (a callback), or the value of a
/// variable or assignment.
fn is_value_position(arena: &AstArena, id: NodeId) -> bool {
    let Some(parent) = arena.parent(id) else {
        return false;
    };
    let field = arena.node(id).field;
    match arena.kind(parent) {
        "arguments" => true,
        "let_declaration" => field == Some("value"),
        "assignment_expression" => field == Some("right"),
        "field_initializer" => field == Some("value"),
        _ => false,
    }
}

/// A type name used as a type (SPEC §7.3), excluding: a name being declared
/// (`struct Order`), the name part of `models::Order` (reported as a
/// whole), the type of a struct expression (a `New` reference), the type
/// and trait of an `impl` block (its methods belong to the type; the trait
/// is an `Extends` reference) and the bounds of a trait (also `Extends`).
fn is_type_reference(arena: &AstArena, id: NodeId) -> bool {
    let Some(parent) = arena.parent(id) else {
        return false;
    };
    let field = arena.node(id).field;
    match arena.kind(parent) {
        "struct_item" | "enum_item" | "union_item" | "trait_item" | "type_item"
        | "associated_type" | "type_parameter"
            if field == Some("name") =>
        {
            return false;
        }
        "scoped_type_identifier" => return false,
        _ => {}
    }
    let mut head = id;
    while let Some(p) = arena
        .parent(head)
        .filter(|&p| {
            matches!(
                arena.kind(p),
                "generic_type" | "reference_type" | "pointer_type"
            )
        })
        .filter(|_| arena.node(head).field == Some("type"))
    {
        head = p;
    }
    let Some(owner) = arena.parent(head) else {
        return true;
    };
    let head_field = arena.node(head).field;
    match arena.kind(owner) {
        "struct_expression" => head_field != Some("name"),
        "impl_item" => !matches!(head_field, Some("type" | "trait")),
        "trait_bounds" => arena
            .parent(owner)
            .is_none_or(|g| arena.kind(g) != "trait_item"),
        _ => true,
    }
}

/// Whether `name` is a generic type parameter in scope: declared by an
/// enclosing function, `impl`, type or trait (`fn first<T>`, `impl<T>`).
fn is_type_parameter(arena: &AstArena, id: NodeId, name: &str) -> bool {
    let mut current = arena.parent(id);
    while let Some(node) = current {
        if let Some(params) = arena.child_by_field(node, "type_parameters")
            && arena.named_children(params).any(|p| {
                let declared = match arena.kind(p) {
                    "type_parameter" | "const_parameter" => arena.child_by_field(p, "name"),
                    "type_identifier" => Some(p),
                    _ => None,
                };
                declared.and_then(|d| arena.label(d)) == Some(name)
            })
        {
            return true;
        }
        current = arena.parent(node);
    }
    false
}

// ---------------------------------------------------------------------------
// Entry points
// ---------------------------------------------------------------------------

/// `#[get("/users")]` (actix-web, Rocket) on a function.
fn route_attribute(arena: &AstArena, def_node: NodeId) -> Option<String> {
    if arena.kind(def_node) != ATTRIBUTED_ITEM {
        return None;
    }
    arena
        .children(def_node)
        .iter()
        .filter(|&&c| arena.kind(c) == "attribute_item")
        .filter_map(|&c| arena.named_children(c).next())
        .find_map(|attribute| {
            let name = arena.named_children(attribute).next()?;
            let last = path_text(arena, name);
            let last = last.rsplit("::").next().unwrap_or(&last);
            if !ROUTE_ATTRIBUTES.contains(&last) {
                return None;
            }
            let arguments = arena.child_by_field(attribute, "arguments")?;
            let path = arena
                .named_children(arguments)
                .find(|&a| arena.kind(a) == "string")?;
            arena
                .label(path)
                .is_some_and(|p| p.starts_with("\"/"))
                .then(|| format!("#[{}]", compact_text(arena, attribute)))
        })
}

/// `.route("/users", get(list).post(create))` (axum): every handler named
/// in the method router.
fn axum_route(
    arena: &AstArena,
    call: NodeId,
    owners: &Owners<'_>,
    hints: &mut Vec<EntryPointHint>,
) {
    let Some((Some(_), method)) = arena
        .child_by_field(call, "function")
        .and_then(|f| callee(arena, f))
    else {
        return;
    };
    if method != "route" {
        return;
    }
    let Some(args) = arena.child_by_field(call, "arguments") else {
        return;
    };
    let args: Vec<NodeId> = arena.named_children(args).collect();
    let [path, router] = args[..] else {
        return;
    };
    if arena.kind(path) != "string" || !arena.label(path).is_some_and(|p| p.starts_with("\"/")) {
        return;
    }
    for id in arena.subtree_range(router) {
        if arena.kind(id) != "call_expression" {
            continue;
        }
        let Some((_, name)) = arena
            .child_by_field(id, "function")
            .and_then(|f| callee(arena, f))
        else {
            continue;
        };
        if !ROUTE_HANDLERS.contains(&name.as_str()) {
            continue;
        }
        let Some(handler) = arena
            .child_by_field(id, "arguments")
            .and_then(|a| arena.named_children(a).next())
        else {
            continue;
        };
        let symbol = match arena.kind(handler) {
            "identifier" => arena.label(handler).unwrap_or_default().to_string(),
            "scoped_identifier" => path_text(arena, handler)
                .rsplit("::")
                .next()
                .unwrap_or_default()
                .to_string(),
            "closure_expression" => owners.name(call),
            _ => continue,
        };
        hints.push(EntryPointHint {
            kind: EntryPointKind::HttpRoute,
            symbol,
            line: arena.node(call).span.start_line,
            evidence: format!(".route({}, {name}(...))", arena.text(path)),
        });
    }
}
