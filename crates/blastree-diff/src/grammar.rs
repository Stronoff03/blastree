//! The few grammar facts the classifier needs, for the TS/TSX/JS and Python
//! grammars. Kind and field names are tree-sitter's.

use blastree_ast::{AstArena, NodeId};

/// Fields that hold a parameter's default value.
pub(crate) const DEFAULT_VALUE_FIELDS: [&str; 2] = ["value", "right"];

/// Field of a function's parameter list (also the synthetic arrow wrapper).
pub(crate) const PARAMETERS_FIELD: &str = "parameters";

/// True if `id` is an identifier that binds a local name: a parameter, a
/// declared variable, an assignment or loop target, an `except ... as` or
/// `with ... as` target, or a comprehension variable.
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
            "variable_declarator" | "default_parameter" | "typed_default_parameter"
        ),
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
        ),
    }
}

/// `import "./polyfill"`: an import that only runs the module.
pub(crate) fn is_side_effect_import(arena: &AstArena, id: NodeId) -> bool {
    arena.kind(id) == "import_statement"
        && arena.child_by_field(id, "source").is_some()
        && !arena
            .children(id)
            .iter()
            .any(|&c| arena.kind(c) == "import_clause")
}

/// `export { a } from "./m"` or `export * from "./m"`.
pub(crate) fn is_reexport(arena: &AstArena, id: NodeId) -> bool {
    arena.kind(id) == "export_statement" && arena.child_by_field(id, "source").is_some()
}

/// The identifier that names a definition node, if any.
pub(crate) fn definition_name_node(arena: &AstArena, def_node: NodeId) -> Option<NodeId> {
    arena.child_by_field(def_node, "name").or_else(|| {
        arena
            .child_by_field(def_node, "definition")
            .and_then(|d| arena.child_by_field(d, "name"))
    })
}
