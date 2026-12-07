//! Python adapter.

use tree_sitter::Node;

use super::{
    AtomicLeaf, LanguageAdapter, NodeTreatment, Owners, Unordered, compact_text, disambiguate,
    qualify, type_hash,
};
use crate::{
    canon,
    symbols::{
        EntryPointHint, EntryPointKind, ImportedName, MODULE_SYMBOL, Param, ParamKind,
        ReferenceKind, Signature, SymbolDef, SymbolReference,
    },
    types::{AstArena, LanguageId, NodeId, SemanticRole, TriviaKind},
};

pub(crate) struct PythonAdapter;

pub(crate) static PYTHON: PythonAdapter = PythonAdapter;

const DELIMITERS: &[&str] = &[",", ";", "(", ")", "[", "]", "{", "}"];

const ROUTE_METHODS: &[&str] = &[
    "get",
    "post",
    "put",
    "patch",
    "delete",
    "route",
    "api_route",
    "head",
    "options",
    "websocket",
];

impl LanguageAdapter for PythonAdapter {
    fn language(&self) -> LanguageId {
        LanguageId::Python
    }

    fn tree_sitter_language(&self) -> tree_sitter::Language {
        tree_sitter_python::LANGUAGE.into()
    }

    fn treatment(&self, node: &Node<'_>, _source: &[u8]) -> NodeTreatment {
        let kind = node.kind();
        if kind == "comment" {
            return NodeTreatment::Trivia(TriviaKind::Comment);
        }
        if kind == "line_continuation" {
            return NodeTreatment::Drop;
        }
        if is_docstring(node) {
            return NodeTreatment::Trivia(TriviaKind::Docstring);
        }
        if !node.is_named() {
            return if DELIMITERS.contains(&kind) {
                NodeTreatment::Drop
            } else {
                NodeTreatment::Keep
            };
        }
        match kind {
            "string" if !has_child_kind(node, "interpolation") => NodeTreatment::Atomic,
            "integer" | "float" => NodeTreatment::Atomic,
            "parenthesized_expression" => NodeTreatment::Unwrap,
            // `class A():` is `class A:` (Black removes the parentheses).
            "argument_list"
                if node.named_child_count() == 0
                    && node
                        .parent()
                        .is_some_and(|p| p.kind() == "class_definition") =>
            {
                NodeTreatment::Drop
            }
            _ => NodeTreatment::Keep,
        }
    }

    fn canonical_kind(&self, kind: &'static str) -> &'static str {
        match kind {
            // `return 1, 2` is the same tuple as `return (1, 2)`.
            "expression_list" => "tuple",
            "pattern_list" => "tuple_pattern",
            kind => kind,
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
            "string" => AtomicLeaf {
                kind: "string",
                label: canon::decode_py_string(raw)
                    .map(|s| s.label())
                    .unwrap_or_else(|| raw.to_string()),
            },
            _ => AtomicLeaf {
                kind,
                label: canon::py_number(raw),
            },
        }
    }

    fn leaf_label(&self, node: &Node<'_>, raw: &str) -> String {
        match node.kind() {
            // Quote style of f-strings: keep the meaningful prefix letters only.
            "string_start" => {
                let mut prefix: Vec<char> = raw
                    .chars()
                    .filter(|c| c.is_ascii_alphabetic())
                    .map(|c| c.to_ascii_lowercase())
                    .filter(|&c| c != 'u')
                    .collect();
                prefix.sort_unstable();
                prefix.into_iter().chain(['"']).collect()
            }
            "string_end" => "\"".to_string(),
            _ => raw.to_string(),
        }
    }

    fn unordered_children(&self, kind: &str) -> Unordered {
        match kind {
            "import_statement" | "import_from_statement" => Unordered::Field("name"),
            _ => Unordered::No,
        }
    }

    fn classify_role(&self, node: &Node<'_>) -> SemanticRole {
        match node.kind() {
            "module" => SemanticRole::Module,
            "function_definition" if in_class_body(node) => SemanticRole::MethodDef,
            "function_definition" | "lambda" => SemanticRole::FunctionDef,
            "class_definition" => SemanticRole::ClassOrStructDef,
            "decorated_definition" => match node.child_by_field_name("definition") {
                Some(def) => self.classify_role(&def),
                None => SemanticRole::Other,
            },
            "import_statement" | "import_from_statement" | "future_import_statement" => {
                SemanticRole::ImportDecl
            }
            "call" => SemanticRole::CallExpr,
            "if_statement"
            | "elif_clause"
            | "else_clause"
            | "for_statement"
            | "while_statement"
            | "try_statement"
            | "except_clause"
            | "finally_clause"
            | "with_statement"
            | "match_statement"
            | "case_clause"
            | "conditional_expression" => SemanticRole::ControlFlow,
            "return_statement" | "raise_statement" | "yield" => SemanticRole::ReturnOrThrow,
            "string" | "concatenated_string" | "integer" | "float" | "true" | "false" | "none" => {
                SemanticRole::Literal
            }
            "type" => SemanticRole::TypeAnnotation,
            _ => SemanticRole::Other,
        }
    }

    fn extract_definitions(&self, arena: &AstArena) -> Vec<SymbolDef> {
        let mut defs = Vec::new();
        collect_definitions(arena, arena.root, &mut Vec::new(), false, &mut defs);
        apply_exports(arena, &mut defs);
        disambiguate(&mut defs);
        defs
    }

    fn extract_references(&self, arena: &AstArena, defs: &[SymbolDef]) -> Vec<SymbolReference> {
        let owners = Owners::new(arena, defs);
        let mut out = Vec::new();
        for id in 0..arena.len() as NodeId {
            collect_references(arena, id, &owners, &mut out);
        }
        out
    }

    fn entry_point_hints(&self, arena: &AstArena, defs: &[SymbolDef]) -> Vec<EntryPointHint> {
        let mut hints = Vec::new();
        for def in defs {
            if arena.kind(def.node) == "decorated_definition" {
                for decorator in arena
                    .named_children(def.node)
                    .filter(|&c| arena.kind(c) == "decorator")
                {
                    decorator_entry_point(arena, def, decorator, &mut hints);
                }
            }
            if def.qualified_name == "main" && def.role == SemanticRole::FunctionDef {
                hints.push(EntryPointHint {
                    kind: EntryPointKind::Main,
                    symbol: def.qualified_name.clone(),
                    line: def.span.start_line,
                    evidence: "def main".to_string(),
                });
            }
        }
        for &stmt in arena.children(arena.root) {
            if arena.kind(stmt) != "if_statement" {
                continue;
            }
            let Some(condition) = arena.child_by_field(stmt, "condition") else {
                continue;
            };
            let text = compact_text(arena, condition).replace('\'', "\"");
            if text == "__name__==\"__main__\"" || text == "\"__main__\"==__name__" {
                hints.push(EntryPointHint {
                    kind: EntryPointKind::Main,
                    symbol: MODULE_SYMBOL.to_string(),
                    line: arena.node(stmt).span.start_line,
                    evidence: "if __name__ == \"__main__\"".to_string(),
                });
            }
        }
        hints.sort_by(|a, b| (a.line, &a.symbol).cmp(&(b.line, &b.symbol)));
        hints
    }
}

fn has_child_kind(node: &Node<'_>, kind: &str) -> bool {
    let mut cursor = node.walk();
    node.children(&mut cursor).any(|c| c.kind() == kind)
}

/// A string statement that is the first statement of a module, class or
/// function body (SPEC §6.2a).
fn is_docstring(node: &Node<'_>) -> bool {
    if node.kind() != "expression_statement" || node.named_child_count() != 1 {
        return false;
    }
    let is_string = node
        .named_child(0)
        .is_some_and(|c| matches!(c.kind(), "string" | "concatenated_string"));
    if !is_string {
        return false;
    }
    let Some(parent) = node.parent() else {
        return false;
    };
    let body_of_definition = match parent.kind() {
        "module" => true,
        "block" => parent
            .parent()
            .is_some_and(|g| matches!(g.kind(), "function_definition" | "class_definition")),
        _ => false,
    };
    if !body_of_definition {
        return false;
    }
    let mut cursor = parent.walk();
    let first = parent
        .named_children(&mut cursor)
        .find(|c| c.kind() != "comment");
    first == Some(*node)
}

fn in_class_body(node: &Node<'_>) -> bool {
    let mut current = node.parent();
    if current.is_some_and(|p| p.kind() == "decorated_definition") {
        current = current.and_then(|p| p.parent());
    }
    current.is_some_and(|block| {
        block.kind() == "block"
            && block
                .parent()
                .is_some_and(|c| c.kind() == "class_definition")
    })
}

// ---------------------------------------------------------------------------
// Definitions
// ---------------------------------------------------------------------------

fn collect_definitions(
    arena: &AstArena,
    id: NodeId,
    scope: &mut Vec<String>,
    in_class: bool,
    out: &mut Vec<SymbolDef>,
) {
    let (definition, node) = match arena.kind(id) {
        "decorated_definition" => match arena.child_by_field(id, "definition") {
            Some(def) => (def, id),
            None => return,
        },
        "function_definition" | "class_definition" => (id, id),
        _ => {
            for &child in arena.children(id) {
                collect_definitions(arena, child, scope, in_class, out);
            }
            return;
        }
    };
    let Some(name) = arena
        .child_by_field(definition, "name")
        .and_then(|n| arena.label(n))
        .map(str::to_string)
    else {
        return;
    };
    let is_class = arena.kind(definition) == "class_definition";
    let role = match (is_class, in_class) {
        (true, _) => SemanticRole::ClassOrStructDef,
        (false, true) => SemanticRole::MethodDef,
        (false, false) => SemanticRole::FunctionDef,
    };
    out.push(SymbolDef {
        qualified_name: qualify(scope, &name),
        name: name.clone(),
        role,
        node,
        is_exported: false,
        export_names: Vec::new(),
        signature: (!is_class).then(|| signature(arena, definition)),
        span: arena.node(node).span,
    });
    if let Some(body) = arena.child_by_field(definition, "body") {
        scope.push(name);
        collect_definitions(arena, body, scope, is_class, out);
        scope.pop();
    }
}

fn apply_exports(arena: &AstArena, defs: &mut [SymbolDef]) {
    let all = dunder_all(arena);
    let mut exported_classes = Vec::new();
    for def in defs.iter_mut() {
        if def.qualified_name != def.name {
            continue;
        }
        def.is_exported = match &all {
            Some(names) => names.contains(&def.name),
            None => !def.name.starts_with('_'),
        };
        if def.is_exported {
            def.export_names = vec![def.name.clone()];
            if def.role == SemanticRole::ClassOrStructDef {
                exported_classes.push(def.qualified_name.clone());
            }
        }
    }
    for def in defs.iter_mut() {
        if def.role != SemanticRole::MethodDef {
            continue;
        }
        let is_dunder = def.name.starts_with("__") && def.name.ends_with("__");
        if def.name.starts_with('_') && !is_dunder {
            continue;
        }
        if let Some((class, _)) = def.qualified_name.rsplit_once('.')
            && exported_classes.iter().any(|c| c == class)
        {
            def.is_exported = true;
        }
    }
}

/// Names listed in a module-level `__all__ = [...]` (or `+=`), if present.
fn dunder_all(arena: &AstArena) -> Option<Vec<String>> {
    let mut names: Option<Vec<String>> = None;
    for &stmt in arena.children(arena.root) {
        for assign in arena.named_children(stmt) {
            if !matches!(arena.kind(assign), "assignment" | "augmented_assignment") {
                continue;
            }
            let target = arena
                .child_by_field(assign, "left")
                .and_then(|l| arena.label(l));
            if target != Some("__all__") {
                continue;
            }
            let Some(list) = arena.child_by_field(assign, "right") else {
                continue;
            };
            let entries = names.get_or_insert_with(Vec::new);
            for item in arena.named_children(list) {
                if arena.kind(item) == "string"
                    && let Some(s) = canon::decode_py_string(arena.text(item))
                {
                    entries.push(s.value);
                }
            }
        }
    }
    names
}

// ---------------------------------------------------------------------------
// Signatures
// ---------------------------------------------------------------------------

fn signature(arena: &AstArena, function: NodeId) -> Signature {
    let mut params = Vec::new();
    if let Some(list) = arena.child_by_field(function, "parameters") {
        let items: Vec<NodeId> = arena.named_children(list).collect();
        let separator = items
            .iter()
            .position(|&p| arena.kind(p) == "positional_separator");
        let mut keyword_only = false;
        for (index, &item) in items.iter().enumerate() {
            match arena.kind(item) {
                "positional_separator" => continue,
                "keyword_separator" => {
                    keyword_only = true;
                    continue;
                }
                _ => {}
            }
            let Some(mut param) = param(arena, item) else {
                continue;
            };
            match param.kind {
                ParamKind::Rest => keyword_only = true,
                ParamKind::KeywordRest => {}
                _ if separator.is_some_and(|s| index < s) => param.kind = ParamKind::PositionalOnly,
                _ if keyword_only => param.kind = ParamKind::KeywordOnly,
                _ => {}
            }
            params.push(param);
        }
    }
    Signature {
        params,
        return_type: arena
            .child_by_field(function, "return_type")
            .map(|t| arena.canonical_text(t)),
        return_type_hash: arena
            .child_by_field(function, "return_type")
            .map(|t| type_hash(arena, t)),
        is_async: arena.has_token(function, "async"),
        is_generator: arena
            .child_by_field(function, "body")
            .is_some_and(|body| contains_own_yield(arena, body)),
    }
}

fn param(arena: &AstArena, id: NodeId) -> Option<Param> {
    let label = |n: NodeId| arena.label(n).map(str::to_string);
    let type_text = arena
        .child_by_field(id, "type")
        .map(|t| arena.canonical_text(t));
    let type_hash = arena
        .child_by_field(id, "type")
        .map(|t| type_hash(arena, t));
    let (name, kind, optional) = match arena.kind(id) {
        "identifier" => (label(id)?, ParamKind::Positional, false),
        "default_parameter" | "typed_default_parameter" => (
            label(arena.child_by_field(id, "name")?)?,
            ParamKind::Positional,
            true,
        ),
        "typed_parameter" => {
            let inner = arena.named_children(id).next()?;
            match arena.kind(inner) {
                "identifier" => (label(inner)?, ParamKind::Positional, false),
                "list_splat_pattern" => (splat_name(arena, inner), ParamKind::Rest, false),
                "dictionary_splat_pattern" => {
                    (splat_name(arena, inner), ParamKind::KeywordRest, false)
                }
                _ => return None,
            }
        }
        "list_splat_pattern" => (splat_name(arena, id), ParamKind::Rest, false),
        "dictionary_splat_pattern" => (splat_name(arena, id), ParamKind::KeywordRest, false),
        _ => return None,
    };
    Some(Param {
        name,
        kind,
        optional,
        type_text,
        type_hash,
    })
}

fn splat_name(arena: &AstArena, id: NodeId) -> String {
    arena
        .named_children(id)
        .find_map(|n| arena.label(n))
        .unwrap_or_default()
        .to_string()
}

/// True if `body` contains a `yield` that belongs to this function and not to
/// a nested function, lambda or class.
fn contains_own_yield(arena: &AstArena, body: NodeId) -> bool {
    let mut id = body;
    let end = body + arena.node(body).size;
    while id < end {
        match arena.kind(id) {
            "yield" => return true,
            "function_definition" | "lambda" | "class_definition" => {
                id += arena.node(id).size;
                continue;
            }
            _ => id += 1,
        }
    }
    false
}

// ---------------------------------------------------------------------------
// References
// ---------------------------------------------------------------------------

fn collect_references(
    arena: &AstArena,
    id: NodeId,
    owners: &Owners<'_>,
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
    let parent = arena.parent(id);
    let parent_kind = parent.map(|p| arena.kind(p));
    match arena.kind(id) {
        "import_statement" => {
            for name in arena.children_by_field(id, "name") {
                let (module, local) = match arena.kind(name) {
                    "aliased_import" => (
                        arena
                            .child_by_field(name, "name")
                            .map(|n| compact_text(arena, n))
                            .unwrap_or_default(),
                        arena
                            .child_by_field(name, "alias")
                            .and_then(|a| arena.label(a))
                            .unwrap_or_default()
                            .to_string(),
                    ),
                    _ => {
                        let module = compact_text(arena, name);
                        // `import pkg.sub` binds `pkg`.
                        let local = module.split('.').next().unwrap_or_default().to_string();
                        (module, local)
                    }
                };
                push(
                    "*".into(),
                    ReferenceKind::Import {
                        module,
                        imported: ImportedName::Namespace,
                        local,
                    },
                );
            }
        }
        "import_from_statement" => {
            let module = arena
                .child_by_field(id, "module_name")
                .map(|m| compact_text(arena, m))
                .unwrap_or_default();
            let import = |imported: ImportedName, local: String| ReferenceKind::Import {
                module: module.clone(),
                imported,
                local,
            };
            if arena
                .named_children(id)
                .any(|c| arena.kind(c) == "wildcard_import")
            {
                push("*".into(), import(ImportedName::Namespace, "*".into()));
            }
            for name in arena.children_by_field(id, "name") {
                let (imported, local) = match arena.kind(name) {
                    "aliased_import" => (
                        arena
                            .child_by_field(name, "name")
                            .map(|n| compact_text(arena, n))
                            .unwrap_or_default(),
                        arena
                            .child_by_field(name, "alias")
                            .and_then(|a| arena.label(a))
                            .unwrap_or_default()
                            .to_string(),
                    ),
                    _ => {
                        let n = compact_text(arena, name);
                        (n.clone(), n)
                    }
                };
                push(
                    imported.clone(),
                    import(ImportedName::Named(imported), local),
                );
            }
        }
        "call" if parent_kind != Some("decorator") => {
            if let Some((qualifier, target)) = arena
                .child_by_field(id, "function")
                .and_then(|f| callee(arena, f))
            {
                push(target, ReferenceKind::Call { qualifier });
            }
        }
        "decorator" => {
            let Some(expr) = arena.named_children(id).next() else {
                return;
            };
            let head = if arena.kind(expr) == "call" {
                arena.child_by_field(expr, "function")
            } else {
                Some(expr)
            };
            if let Some((qualifier, target)) = head.and_then(|h| callee(arena, h)) {
                push(target, ReferenceKind::Decorator { qualifier });
            }
        }
        "class_definition" => {
            if let Some(bases) = arena.child_by_field(id, "superclasses") {
                for base in arena.named_children(bases) {
                    if let Some((_, target)) = callee(arena, base) {
                        push(target, ReferenceKind::Extends);
                    }
                }
            }
        }
        "identifier" if is_value_position(arena, id) => {
            if let Some(label) = arena.label(id) {
                push(label.to_string(), ReferenceKind::ValueRef);
            }
        }
        "identifier"
            if !matches!(parent_kind, Some("attribute"))
                && in_annotation(arena, id)
                && !arena
                    .label(id)
                    .is_some_and(|l| is_type_parameter(arena, id, l)) =>
        {
            if let Some(label) = arena.label(id) {
                push(
                    label.to_string(),
                    ReferenceKind::TypeRef { qualifier: None },
                );
            }
        }
        // `models.Order`: the whole chain, once, at its outermost node.
        "attribute" if !matches!(parent_kind, Some("attribute")) && in_annotation(arena, id) => {
            if let Some((qualifier, target)) = callee(arena, id) {
                push(target, ReferenceKind::TypeRef { qualifier });
            }
        }
        // A forward reference: `-> "Order"`, `list["models.Order"]`.
        "string" if in_annotation(arena, id) => {
            if let Some((qualifier, target)) = forward_reference(arena.text(id)) {
                push(target, ReferenceKind::TypeRef { qualifier });
            }
        }
        _ => {}
    }
}

/// Whether `id` is part of a type annotation (SPEC §7.3): a parameter,
/// return or variable annotation, or the right side of a `type` alias
/// statement. Names inside a call within the annotation
/// (`Annotated[int, Field(gt=0)]`) are calls and values, not types; the
/// declared type parameters of a generic (`def f[T]`) and the left side of
/// `type Alias = ...` are declarations.
fn in_annotation(arena: &AstArena, id: NodeId) -> bool {
    let mut in_type = false;
    let mut child = id;
    let mut current = arena.parent(id);
    while let Some(node) = current {
        match arena.kind(node) {
            "call" | "lambda" | "argument_list" | "keyword_argument" if !in_type => return false,
            "type" => in_type = true,
            "type_parameter" if arena.node(node).field == Some("type_parameters") => {
                return false;
            }
            "type_alias_statement" => return arena.node(child).field == Some("right"),
            "block"
            | "module"
            | "expression_statement"
            | "function_definition"
            | "class_definition" => return in_type,
            _ => {}
        }
        child = node;
        current = arena.parent(node);
    }
    in_type
}

/// Whether `name` is a type parameter in scope: declared by an enclosing
/// generic function or class (`def f[T]`, `class Box[T]`, PEP 695) or by
/// the enclosing `type Alias[T] = ...`.
fn is_type_parameter(arena: &AstArena, id: NodeId, name: &str) -> bool {
    let declares = |params: NodeId| {
        let mut stack = vec![params];
        while let Some(node) = stack.pop() {
            if arena.kind(node) == "identifier" && arena.label(node) == Some(name) {
                return true;
            }
            // A bound's own names (`T: Base`) are not declarations, but they
            // are not uses either; any match on the parameter list is enough.
            stack.extend(arena.named_children(node));
        }
        false
    };
    let mut current = arena.parent(id);
    while let Some(node) = current {
        let params = match arena.kind(node) {
            "function_definition" | "class_definition" => {
                arena.child_by_field(node, "type_parameters")
            }
            "type_alias_statement" => arena
                .child_by_field(node, "left")
                .and_then(|left| arena.named_children(left).next())
                .filter(|&g| arena.kind(g) == "generic_type")
                .and_then(|g| {
                    arena
                        .named_children(g)
                        .find(|c| arena.kind(*c) == "type_parameter")
                }),
            _ => None,
        };
        if params.is_some_and(declares) {
            return true;
        }
        current = arena.parent(node);
    }
    false
}

/// `"Order"` or `'models.Order'`: a string annotation that is a plain
/// dotted name. Strings with a prefix or anything else are not names.
fn forward_reference(raw: &str) -> Option<(Option<String>, String)> {
    let quote = raw.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    let inner = raw.strip_prefix(quote)?.strip_suffix(quote)?;
    let is_name = |s: &str| {
        let mut chars = s.chars();
        chars.next().is_some_and(|c| c == '_' || c.is_alphabetic())
            && chars.all(|c| c == '_' || c.is_alphanumeric())
    };
    if inner.is_empty() || !inner.split('.').all(is_name) {
        return None;
    }
    match inner.rsplit_once('.') {
        Some((qualifier, name)) => Some((Some(qualifier.to_string()), name.to_string())),
        None => Some((None, inner.to_string())),
    }
}

fn callee(arena: &AstArena, id: NodeId) -> Option<(Option<String>, String)> {
    match arena.kind(id) {
        "identifier" => Some((None, arena.label(id)?.to_string())),
        "attribute" => {
            let attribute = arena.child_by_field(id, "attribute")?;
            let object = arena.child_by_field(id, "object")?;
            Some((
                Some(qualifier_text(arena, object)),
                arena.label(attribute)?.to_string(),
            ))
        }
        _ => None,
    }
}

fn qualifier_text(arena: &AstArena, id: NodeId) -> String {
    match arena.kind(id) {
        "identifier" => arena.label(id).unwrap_or_default().to_string(),
        "attribute" => {
            let object = arena
                .child_by_field(id, "object")
                .map(|o| qualifier_text(arena, o))
                .unwrap_or_default();
            let attribute = arena
                .child_by_field(id, "attribute")
                .and_then(|a| arena.label(a))
                .unwrap_or_default();
            format!("{object}.{attribute}")
        }
        "call" => {
            let function = arena
                .child_by_field(id, "function")
                .map(|f| qualifier_text(arena, f))
                .unwrap_or_default();
            format!("{function}()")
        }
        _ => compact_text(arena, id),
    }
}

fn is_value_position(arena: &AstArena, id: NodeId) -> bool {
    let Some(parent) = arena.parent(id) else {
        return false;
    };
    let field = arena.node(id).field;
    match arena.kind(parent) {
        // Base classes are `Extends`, not values.
        "argument_list" => arena.node(parent).field != Some("superclasses"),
        "keyword_argument" | "pair" => field == Some("value"),
        "assignment" => field == Some("right"),
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// Entry points
// ---------------------------------------------------------------------------

fn decorator_entry_point(
    arena: &AstArena,
    def: &SymbolDef,
    decorator: NodeId,
    hints: &mut Vec<EntryPointHint>,
) {
    let Some(expr) = arena.named_children(decorator).next() else {
        return;
    };
    let head = if arena.kind(expr) == "call" {
        arena.child_by_field(expr, "function").unwrap_or(expr)
    } else {
        expr
    };
    let Some((qualifier, name)) = callee(arena, head) else {
        return;
    };
    let kind = match (qualifier.is_some(), name.as_str()) {
        (true, n) if ROUTE_METHODS.contains(&n) => EntryPointKind::HttpRoute,
        (true, "task" | "periodic_task") | (_, "shared_task") => EntryPointKind::ScheduledJob,
        _ => return,
    };
    hints.push(EntryPointHint {
        kind,
        symbol: def.qualified_name.clone(),
        line: arena.node(decorator).span.start_line,
        evidence: format!("@{}", compact_text(arena, head)),
    });
}
