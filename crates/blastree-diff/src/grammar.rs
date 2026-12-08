//! The few grammar facts the classifier needs, for the TS/TSX/JS, Python,
//! Go and Rust grammars. Kind and field names are tree-sitter's.

use blastree_ast::{AstArena, NodeId, lang::ATTRIBUTED_ITEM};

/// Fields that hold a parameter's default value.
pub(crate) const DEFAULT_VALUE_FIELDS: [&str; 2] = ["value", "right"];

/// Field of a function's parameter list (also the synthetic arrow wrapper).
pub(crate) const PARAMETERS_FIELD: &str = "parameters";

/// True if `id` is an identifier that binds a local name: a parameter, a
/// declared variable, an assignment or loop target, an `except ... as` or
/// `with ... as` target, a comprehension variable, a Go `:=` target, or a
/// Rust closure parameter or pattern binding (`Some(x)`, `mut x`).
pub(crate) fn is_binding_identifier(arena: &AstArena, id: NodeId) -> bool {
    let node = arena.node(id);
    if node.kind != "identifier" {
        return false;
    }
    let Some(parent) = node.parent else {
        return false;
    };
    let parent_kind = arena.kind(parent);
    match node.field {
        Some("pattern" | "parameter") => true,
        Some("name") => matches!(
            parent_kind,
            "variable_declarator"
                | "default_parameter"
                | "typed_default_parameter"
                | "parameter_declaration"
                | "variadic_parameter_declaration"
                | "var_spec"
                | "const_spec"
        ),
        None if parent_kind == "expression_list" => is_go_short_declaration(arena, parent),
        Some("left") => matches!(
            parent_kind,
            "for_in_statement"
                | "for_statement"
                | "assignment"
                | "for_in_clause"
                | "assignment_pattern"
        ),
        _ => matches!(
            parent_kind,
            "formal_parameters"
                | "parameters"
                | "lambda_parameters"
                | "rest_pattern"
                | "list_splat_pattern"
                | "dictionary_splat_pattern"
                | "typed_parameter"
                | "pattern_list"
                | "tuple_pattern"
                | "list_pattern"
                | "array_pattern"
                | "as_pattern_target"
                | "closure_parameters"
                | "tuple_struct_pattern"
                | "mut_pattern"
                | "ref_pattern"
                | "slice_pattern"
                | "match_pattern"
        ),
    }
}

/// The left side of a Go `:=` (`x, err := f()`, `for k, v := range m`,
/// `case v := <-ch`, `switch t := x.(type)`), which declares its names.
fn is_go_short_declaration(arena: &AstArena, list: NodeId) -> bool {
    let Some(statement) = arena.parent(list) else {
        return false;
    };
    match (arena.node(list).field, arena.kind(statement)) {
        (Some("left"), "short_var_declaration") => true,
        (Some("left"), "range_clause" | "receive_statement") => arena.has_token(statement, ":="),
        (Some("alias"), "type_switch_statement") => true,
        _ => false,
    }
}

/// `import "./polyfill"` or Go `import _ "embed"`: an import that only runs
/// the module.
pub(crate) fn is_side_effect_import(arena: &AstArena, id: NodeId) -> bool {
    match arena.kind(id) {
        "import_statement" => {
            arena.child_by_field(id, "source").is_some()
                && !arena
                    .children(id)
                    .iter()
                    .any(|&c| arena.kind(c) == "import_clause")
        }
        "import_declaration" => {
            let mut specs = arena
                .subtree_range(id)
                .filter(|&x| arena.kind(x) == "import_spec")
                .peekable();
            specs.peek().is_some()
                && specs.all(|spec| {
                    arena
                        .child_by_field(spec, "name")
                        .is_some_and(|n| arena.kind(n) == "blank_identifier")
                })
        }
        _ => false,
    }
}

/// `export { a } from "./m"` or `export * from "./m"`. Rust `pub use` is
/// compared by the names it re-exports instead.
pub(crate) fn is_reexport(arena: &AstArena, id: NodeId) -> bool {
    arena.kind(id) == "export_statement" && arena.child_by_field(id, "source").is_some()
}

/// The name of a member that is identified by its name rather than its
/// position, like a definition: a Go struct field (`A, B int`, or the type
/// name of an embedded field) or interface method, or a Rust struct field
/// or enum variant (with its attributes). `None` for other nodes.
pub(crate) fn member_name(arena: &AstArena, id: NodeId) -> Option<String> {
    match arena.kind(id) {
        ATTRIBUTED_ITEM => {
            let item = arena.children(id).last().copied()?;
            matches!(arena.kind(item), "field_declaration" | "enum_variant")
                .then(|| member_name(arena, item))
                .flatten()
        }
        "enum_variant" => arena
            .child_by_field(id, "name")
            .and_then(|n| arena.label(n))
            .map(str::to_string),
        "field_declaration" => {
            let names: Vec<&str> = arena
                .children_by_field(id, "name")
                .filter_map(|n| arena.label(n))
                .collect();
            Some(if names.is_empty() {
                arena
                    .child_by_field(id, "type")
                    .map(|t| arena.canonical_text(t))
                    .unwrap_or_default()
            } else {
                names.join(",")
            })
        }
        "method_elem" => arena
            .child_by_field(id, "name")
            .and_then(|n| arena.label(n))
            .map(str::to_string),
        _ => None,
    }
}

/// The identifier that names a definition node, if any.
pub(crate) fn definition_name_node(arena: &AstArena, def_node: NodeId) -> Option<NodeId> {
    if arena.kind(def_node) == ATTRIBUTED_ITEM {
        let item = arena.children(def_node).last().copied()?;
        return definition_name_node(arena, item);
    }
    arena.child_by_field(def_node, "name").or_else(|| {
        arena
            .child_by_field(def_node, "definition")
            .and_then(|d| arena.child_by_field(d, "name"))
    })
}
