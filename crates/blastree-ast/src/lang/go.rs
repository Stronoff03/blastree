//! Go adapter.

use tree_sitter::Node;

use super::{
    AtomicLeaf, LanguageAdapter, NodeTreatment, Owners, SyntheticWrap, Unordered, compact_text,
    disambiguate, type_hash,
};
use crate::{
    canon,
    hash::internal_hash,
    symbols::{
        EntryPointHint, EntryPointKind, ImportedName, Param, ParamKind, ReferenceKind, Signature,
        SymbolDef, SymbolReference,
    },
    types::{AstArena, Hash32, LanguageId, NodeId, SemanticRole, TriviaKind},
};

pub(crate) struct GoAdapter;

pub(crate) static GO: GoAdapter = GoAdapter;

const DELIMITERS: &[&str] = &[",", ";", "(", ")", "[", "]", "{", "}"];

/// `import "a"` is the same as `import ("a")`, and `var x int` the same as
/// `var (x int)`: the bare spec gets the list node of the grouped form.
const IMPORT_LIST_WRAP: SyntheticWrap = SyntheticWrap {
    layers: &[("import_spec_list", None)],
    inner_field: None,
};
const VAR_LIST_WRAP: SyntheticWrap = SyntheticWrap {
    layers: &[("var_spec_list", None)],
    inner_field: None,
};

/// Methods that register an HTTP handler when their first argument is a
/// path: `net/http` and gorilla/mux (`HandleFunc`, `Handle`), gin and echo
/// (`GET`...), chi and fiber (`Get`...).
const ROUTE_METHODS: &[&str] = &[
    "HandleFunc",
    "Handle",
    "GET",
    "POST",
    "PUT",
    "PATCH",
    "DELETE",
    "HEAD",
    "OPTIONS",
    "Any",
    "Get",
    "Post",
    "Put",
    "Patch",
    "Delete",
    "Head",
    "Options",
];

/// Nodes whose `type` field (or `result` field) is a type annotation.
const TYPED_KINDS: &[&str] = &[
    "parameter_declaration",
    "variadic_parameter_declaration",
    "field_declaration",
    "var_spec",
    "const_spec",
];
const FUNCTION_KINDS: &[&str] = &[
    "function_declaration",
    "method_declaration",
    "func_literal",
    "method_elem",
    "function_type",
];

impl LanguageAdapter for GoAdapter {
    fn language(&self) -> LanguageId {
        LanguageId::Go
    }

    fn tree_sitter_language(&self) -> tree_sitter::Language {
        tree_sitter_go::LANGUAGE.into()
    }

    fn treatment(&self, node: &Node<'_>, source: &[u8]) -> NodeTreatment {
        let kind = node.kind();
        if kind == "comment" {
            return NodeTreatment::Trivia(TriviaKind::Comment);
        }
        if !node.is_named() {
            return if DELIMITERS.contains(&kind) || is_blank_range_token(node, source) {
                NodeTreatment::Drop
            } else {
                NodeTreatment::Keep
            };
        }
        if let Some(treatment) = simplified(node, source) {
            return treatment;
        }
        match kind {
            "interpreted_string_literal"
            | "raw_string_literal"
            | "rune_literal"
            | "int_literal"
            | "float_literal"
            | "imaginary_literal" => NodeTreatment::Atomic,
            "parenthesized_expression" | "parenthesized_type" => NodeTreatment::Unwrap,
            // An empty statement (a stray `;`) does nothing, and `for ;; {}`
            // is `for {}` (gofmt writes the latter).
            "empty_statement" => NodeTreatment::Drop,
            "for_clause" if node.named_child_count() == 0 => NodeTreatment::Drop,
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
            "interpreted_string_literal" | "raw_string_literal" => AtomicLeaf {
                kind: "string",
                label: canon::go_string(raw).unwrap_or_else(|| raw.to_string()),
            },
            "rune_literal" => AtomicLeaf {
                kind,
                label: canon::go_rune(raw).unwrap_or_else(|| raw.to_string()),
            },
            _ => AtomicLeaf {
                kind: "number",
                label: canon::go_number(kind, raw),
            },
        }
    }

    fn synthetic_wrap(&self, node: &Node<'_>, _field: Option<&str>) -> Option<SyntheticWrap> {
        let parent = node.parent()?;
        match (node.kind(), parent.kind()) {
            ("import_spec", "import_declaration") => Some(IMPORT_LIST_WRAP),
            ("var_spec", "var_declaration") => Some(VAR_LIST_WRAP),
            _ => None,
        }
    }

    fn unordered_children(&self, kind: &str) -> Unordered {
        match kind {
            // gofmt sorts imports; their order never matters.
            "import_spec_list" => Unordered::All,
            _ => Unordered::No,
        }
    }

    fn classify_role(&self, node: &Node<'_>) -> SemanticRole {
        match node.kind() {
            "source_file" => SemanticRole::Module,
            "function_declaration" | "func_literal" => SemanticRole::FunctionDef,
            "method_declaration" => SemanticRole::MethodDef,
            "type_spec" | "type_alias" => type_role(node),
            "import_declaration" => SemanticRole::ImportDecl,
            "call_expression" => SemanticRole::CallExpr,
            "if_statement"
            | "for_statement"
            | "for_clause"
            | "range_clause"
            | "expression_switch_statement"
            | "type_switch_statement"
            | "select_statement"
            | "expression_case"
            | "type_case"
            | "default_case"
            | "communication_case"
            | "go_statement"
            | "defer_statement"
            | "goto_statement"
            | "break_statement"
            | "continue_statement"
            | "fallthrough_statement" => SemanticRole::ControlFlow,
            "return_statement" => SemanticRole::ReturnOrThrow,
            "interpreted_string_literal"
            | "raw_string_literal"
            | "rune_literal"
            | "int_literal"
            | "float_literal"
            | "imaginary_literal"
            | "nil"
            | "true"
            | "false"
            | "iota" => SemanticRole::Literal,
            _ if is_type_annotation(node) => SemanticRole::TypeAnnotation,
            _ => SemanticRole::Other,
        }
    }

    fn extract_definitions(&self, arena: &AstArena) -> Vec<SymbolDef> {
        let mut defs = Vec::new();
        for &decl in arena.children(arena.root) {
            match arena.kind(decl) {
                "function_declaration" => push_function(arena, decl, None, &mut defs),
                "method_declaration" => {
                    let receiver = receiver_type(arena, decl);
                    push_function(arena, decl, receiver, &mut defs);
                }
                "type_declaration" => {
                    for spec in arena.named_children(decl) {
                        if matches!(arena.kind(spec), "type_spec" | "type_alias") {
                            push_type(arena, spec, &mut defs);
                        }
                    }
                }
                _ => {}
            }
        }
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
        let owners = Owners::new(arena, defs);
        let mut hints = Vec::new();
        if package_name(arena).as_deref() == Some("main") {
            for def in defs {
                if def.qualified_name == "main" && def.role == SemanticRole::FunctionDef {
                    hints.push(EntryPointHint {
                        kind: EntryPointKind::Main,
                        symbol: def.qualified_name.clone(),
                        line: def.span.start_line,
                        evidence: "func main".to_string(),
                    });
                }
            }
        }
        for id in 0..arena.len() as NodeId {
            if arena.kind(id) == "call_expression" {
                call_entry_point(arena, id, &owners, &mut hints);
            }
        }
        hints.sort_by(|a, b| (a.line, &a.symbol).cmp(&(b.line, &b.symbol)));
        hints
    }
}

/// Struct types are classes, interfaces are interfaces, anything else
/// (`type ID string`, `type F func()`, aliases) is a type.
fn type_role(node: &Node<'_>) -> SemanticRole {
    match node.child_by_field_name("type").map(|t| t.kind()) {
        Some("struct_type") => SemanticRole::ClassOrStructDef,
        Some("interface_type") => SemanticRole::InterfaceOrTraitDef,
        _ => SemanticRole::TypeAliasDef,
    }
}

/// The type of a parameter, field, variable or constant, or a function's
/// result.
fn is_type_annotation(node: &Node<'_>) -> bool {
    let Some(parent) = node.parent() else {
        return false;
    };
    let is_field = |name: &str| parent.child_by_field_name(name) == Some(*node);
    (TYPED_KINDS.contains(&parent.kind()) && is_field("type"))
        || (FUNCTION_KINDS.contains(&parent.kind()) && is_field("result"))
}

// ---------------------------------------------------------------------------
// Equivalent spellings (gofmt and `gofmt -s`)
// ---------------------------------------------------------------------------

/// How deep [`literal_type`] follows nested composite literals whose types
/// are elided; deeper literals keep their written type.
const MAX_LITERAL_NESTING: usize = 32;

/// Treatments that give the spellings gofmt and `gofmt -s` rewrite the same
/// tree as their rewritten form (SPEC §6.2):
///
/// - a lone unnamed result in parentheses, `func f() (int)`, is `int`;
/// - `T{...}` as an element, key or value of a composite literal whose
///   element, key or value type is `T` is `{...}`, and `&T{...}` where it is
///   `*T` is `{...}` as well;
/// - `s[a:len(s)]` is `s[a:]`;
/// - `for x, _ = range v` is `for x = range v`, and `for _ = range v` is
///   `for range v`.
///
/// Like gofmt, the composite literal rule only looks at the syntax: it
/// applies when the outer literal's type is written as an array, slice or
/// map type, or is itself elided inside such a literal.
fn simplified(node: &Node<'_>, source: &[u8]) -> Option<NodeTreatment> {
    let parent = node.parent()?;
    match node.kind() {
        "parameter_list" if is_lone_result(node) => Some(NodeTreatment::Unwrap),
        "parameter_declaration" if parent.kind() == "parameter_list" && is_lone_result(&parent) => {
            Some(NodeTreatment::Unwrap)
        }
        "composite_literal" if is_elidable_literal(node, source) => {
            Some(NodeTreatment::UnwrapField("body"))
        }
        "unary_expression"
            if is_address_of(node)
                && node.child_by_field_name("operand").is_some_and(|o| {
                    o.kind() == "composite_literal" && is_elidable_literal(&o, source)
                }) =>
        {
            Some(NodeTreatment::UnwrapField("operand"))
        }
        "call_expression" if is_redundant_len(node, source) => Some(NodeTreatment::Drop),
        "expression_list" if is_range_left(node) && all_blank(node, source) => {
            Some(NodeTreatment::Drop)
        }
        _ if parent.kind() == "expression_list"
            && is_range_left(&parent)
            && parent.named_child(1).as_ref() == Some(node)
            && is_blank(node, source) =>
        {
            Some(NodeTreatment::Drop)
        }
        _ => None,
    }
}

/// A function's result list with a single unnamed type: `(int)`.
fn is_lone_result(list: &Node<'_>) -> bool {
    let Some(function) = list.parent() else {
        return false;
    };
    if !FUNCTION_KINDS.contains(&function.kind())
        || function.child_by_field_name("result").as_ref() != Some(list)
    {
        return false;
    }
    let mut cursor = list.walk();
    let mut decls = list.named_children(&mut cursor).filter(|c| !c.is_extra());
    matches!(
        (decls.next(), decls.next()),
        (Some(decl), None)
            if decl.kind() == "parameter_declaration" && decl.child_by_field_name("name").is_none()
    )
}

fn is_address_of(unary: &Node<'_>) -> bool {
    unary.child_by_field_name("operator").map(|o| o.kind()) == Some("&")
}

/// Two types written the same way, ignoring whitespace.
fn same_type(a: &Node<'_>, b: &Node<'_>, source: &[u8]) -> bool {
    let text = |n: &Node<'_>| -> String {
        n.utf8_text(source)
            .unwrap_or_default()
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect()
    };
    text(a) == text(b)
}

/// `T{...}` where the enclosing literal already says the type is `T`, or
/// `&T{...}` (the literal is the operand of `&`) where it says `*T`.
fn is_elidable_literal(literal: &Node<'_>, source: &[u8]) -> bool {
    let Some(ty) = literal.child_by_field_name("type") else {
        return false;
    };
    let address = literal
        .parent()
        .filter(|p| p.kind() == "unary_expression" && is_address_of(p));
    let position = address.unwrap_or(*literal);
    let Some(mut expected) = element_type(&position, source, 0) else {
        return false;
    };
    if address.is_some() {
        match (expected.kind(), expected.named_child(0)) {
            ("pointer_type", Some(inner)) => expected = inner,
            _ => return false,
        }
    }
    same_type(&ty, &expected, source)
}

/// The type a value in a composite literal must have, when the syntax says
/// it: the element type of an array or slice literal, the key or value type
/// of a map literal.
fn element_type<'t>(value: &Node<'t>, source: &[u8], depth: usize) -> Option<Node<'t>> {
    let element = value.parent().filter(|e| e.kind() == "literal_element")?;
    let parent = element.parent()?;
    let (list, slot) = if parent.kind() == "keyed_element" {
        let is_value = parent.child_by_field_name("value") == Some(element);
        (parent.parent()?, if is_value { "value" } else { "key" })
    } else {
        (parent, "value")
    };
    let container = literal_type(&list, source, depth)?;
    match (container.kind(), slot) {
        ("array_type" | "slice_type" | "implicit_length_array_type", "value") => {
            container.child_by_field_name("element")
        }
        ("map_type", slot) => container.child_by_field_name(slot),
        _ => None,
    }
}

/// The type of a `{...}` literal value: written on its composite literal,
/// or elided and implied by the enclosing literal (dereferenced for `*T`).
fn literal_type<'t>(list: &Node<'t>, source: &[u8], depth: usize) -> Option<Node<'t>> {
    if list.kind() != "literal_value" || depth >= MAX_LITERAL_NESTING {
        return None;
    }
    let parent = list.parent()?;
    match parent.kind() {
        "composite_literal" => parent.child_by_field_name("type"),
        "literal_element" => {
            let ty = element_type(list, source, depth + 1)?;
            if ty.kind() == "pointer_type" {
                ty.named_child(0)
            } else {
                Some(ty)
            }
        }
        _ => None,
    }
}

/// The `len(s)` in `s[a:len(s)]`.
fn is_redundant_len(call: &Node<'_>, source: &[u8]) -> bool {
    let Some(slice) = call.parent().filter(|p| p.kind() == "slice_expression") else {
        return false;
    };
    if slice.child_by_field_name("end").as_ref() != Some(call)
        || slice.child_by_field_name("capacity").is_some()
    {
        return false;
    }
    let text = |n: Node<'_>| n.utf8_text(source).unwrap_or_default();
    let Some(operand) = slice
        .child_by_field_name("operand")
        .filter(|o| o.kind() == "identifier")
    else {
        return false;
    };
    let is_len = call
        .child_by_field_name("function")
        .is_some_and(|f| f.kind() == "identifier" && text(f) == "len");
    let Some(arguments) = call.child_by_field_name("arguments") else {
        return false;
    };
    let mut cursor = arguments.walk();
    let args: Vec<Node<'_>> = arguments
        .named_children(&mut cursor)
        .filter(|a| !a.is_extra())
        .collect();
    is_len
        && matches!(args.as_slice(), [arg] if arg.kind() == "identifier" && text(*arg) == text(operand))
}

/// The `x, _` list on the left of a `for ... range`.
fn is_range_left(list: &Node<'_>) -> bool {
    list.parent().is_some_and(|p| {
        p.kind() == "range_clause" && p.child_by_field_name("left").as_ref() == Some(list)
    })
}

fn is_blank(node: &Node<'_>, source: &[u8]) -> bool {
    matches!(node.kind(), "identifier" | "blank_identifier")
        && node.utf8_text(source).unwrap_or_default() == "_"
}

fn all_blank(list: &Node<'_>, source: &[u8]) -> bool {
    let mut cursor = list.walk();
    let mut items = list
        .named_children(&mut cursor)
        .filter(|c| !c.is_extra())
        .peekable();
    items.peek().is_some() && items.all(|c| is_blank(&c, source))
}

/// The `=` or `:=` of `for _ = range v`, which goes with the blank list.
fn is_blank_range_token(token: &Node<'_>, source: &[u8]) -> bool {
    matches!(token.kind(), "=" | ":=")
        && token.parent().is_some_and(|p| {
            p.kind() == "range_clause"
                && p.child_by_field_name("left")
                    .is_some_and(|l| all_blank(&l, source))
        })
}

/// Go exports a name by starting it with an upper-case letter.
pub(crate) fn is_exported_name(name: &str) -> bool {
    name.chars().next().is_some_and(char::is_uppercase)
}

fn package_name(arena: &AstArena) -> Option<String> {
    let clause = arena
        .children(arena.root)
        .iter()
        .copied()
        .find(|&c| arena.kind(c) == "package_clause")?;
    let name = arena.named_children(clause).next()?;
    arena.label(name).map(str::to_string)
}

// ---------------------------------------------------------------------------
// Definitions
// ---------------------------------------------------------------------------

fn push_function(
    arena: &AstArena,
    decl: NodeId,
    receiver: Option<String>,
    defs: &mut Vec<SymbolDef>,
) {
    let Some(name) = arena
        .child_by_field(decl, "name")
        .and_then(|n| arena.label(n))
        .map(str::to_string)
    else {
        return;
    };
    // A method is exported when both its name and its receiver type are.
    let is_exported = is_exported_name(&name) && receiver.as_deref().is_none_or(is_exported_name);
    let (qualified_name, role) = match &receiver {
        Some(r) => (format!("{r}.{name}"), SemanticRole::MethodDef),
        None => (name.clone(), SemanticRole::FunctionDef),
    };
    defs.push(SymbolDef {
        qualified_name,
        export_names: if is_exported {
            vec![name.clone()]
        } else {
            Vec::new()
        },
        name,
        role,
        node: decl,
        is_exported,
        signature: Some(signature(arena, decl)),
        span: arena.node(decl).span,
    });
}

fn push_type(arena: &AstArena, spec: NodeId, defs: &mut Vec<SymbolDef>) {
    let Some(name) = arena
        .child_by_field(spec, "name")
        .and_then(|n| arena.label(n))
        .map(str::to_string)
    else {
        return;
    };
    let is_exported = is_exported_name(&name);
    defs.push(SymbolDef {
        qualified_name: name.clone(),
        export_names: if is_exported {
            vec![name.clone()]
        } else {
            Vec::new()
        },
        name,
        role: arena.node(spec).role,
        node: spec,
        is_exported,
        signature: None,
        span: arena.node(spec).span,
    });
}

/// The type name of a method's receiver: `Client` for `(c *Client)` and
/// `(l *List[T])`.
fn receiver_type(arena: &AstArena, method: NodeId) -> Option<String> {
    let list = arena.child_by_field(method, "receiver")?;
    let param = arena.named_children(list).next()?;
    let mut ty = arena.child_by_field(param, "type")?;
    loop {
        match arena.kind(ty) {
            "pointer_type" => ty = arena.named_children(ty).next()?,
            "generic_type" => ty = arena.child_by_field(ty, "type")?,
            "type_identifier" => return arena.label(ty).map(str::to_string),
            _ => return None,
        }
    }
}

// ---------------------------------------------------------------------------
// Signatures
// ---------------------------------------------------------------------------

fn signature(arena: &AstArena, function: NodeId) -> Signature {
    let params = arena
        .child_by_field(function, "parameters")
        .map(|list| parameters(arena, list))
        .unwrap_or_default();
    let result = arena.child_by_field(function, "result");
    Signature {
        params,
        return_type: result.map(|r| result_text(arena, r)),
        return_type_hash: result.map(|r| result_hash(arena, r)),
        is_async: false,
        is_generator: false,
    }
}

/// One [`Param`] per declared name; an unnamed parameter has an empty name.
/// Go has no optional or keyword parameters, so every parameter is
/// positional, except a final `...T`.
fn parameters(arena: &AstArena, list: NodeId) -> Vec<Param> {
    let mut out = Vec::new();
    for decl in arena.named_children(list) {
        let kind = match arena.kind(decl) {
            "parameter_declaration" => ParamKind::Positional,
            "variadic_parameter_declaration" => ParamKind::Rest,
            _ => continue,
        };
        let ty = arena.child_by_field(decl, "type");
        let make = |name: String| Param {
            name,
            kind,
            optional: false,
            type_text: ty.map(|t| compact_text(arena, t)),
            type_hash: ty.map(|t| type_hash(arena, t)),
        };
        let names: Vec<String> = arena
            .children_by_field(decl, "name")
            .filter_map(|n| arena.label(n).map(str::to_string))
            .collect();
        if names.is_empty() {
            out.push(make(String::new()));
        } else {
            out.extend(names.into_iter().map(make));
        }
    }
    out
}

/// Types of a result, one per value: names do not matter to callers, so
/// `(n int, err error)` is the same result as `(int, error)`, and `int` the
/// same as `(int)`.
fn result_types(arena: &AstArena, result: NodeId) -> Vec<NodeId> {
    if arena.kind(result) != "parameter_list" {
        return vec![result];
    }
    let mut out = Vec::new();
    for decl in arena.named_children(result) {
        let Some(ty) = arena.child_by_field(decl, "type") else {
            continue;
        };
        let count = arena.children_by_field(decl, "name").count().max(1);
        out.extend(std::iter::repeat_n(ty, count));
    }
    out
}

fn result_text(arena: &AstArena, result: NodeId) -> String {
    let types: Vec<String> = result_types(arena, result)
        .into_iter()
        .map(|t| compact_text(arena, t))
        .collect();
    if types.len() == 1 {
        types.into_iter().next().unwrap_or_default()
    } else {
        format!("({})", types.join(", "))
    }
}

fn result_hash(arena: &AstArena, result: NodeId) -> Hash32 {
    let hashes: Vec<Hash32> = result_types(arena, result)
        .into_iter()
        .map(|t| arena.node(t).subtree_hash)
        .collect();
    internal_hash("result", &hashes)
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
    match arena.kind(id) {
        "import_spec" => {
            let Some(path) = arena
                .child_by_field(id, "path")
                .map(|p| string_value(arena, p))
            else {
                return;
            };
            let alias = arena.child_by_field(id, "name");
            match alias.map(|a| arena.kind(a)) {
                Some("blank_identifier") => push(
                    String::new(),
                    ReferenceKind::Import {
                        module: path,
                        imported: ImportedName::SideEffect,
                        local: String::new(),
                    },
                ),
                // A dot import binds every exported name of the package.
                Some("dot") => push(
                    "*".into(),
                    ReferenceKind::Import {
                        module: path,
                        imported: ImportedName::Namespace,
                        local: "*".into(),
                    },
                ),
                _ => {
                    let local = alias
                        .and_then(|a| arena.label(a))
                        .map_or_else(|| default_package_name(&path), str::to_string);
                    push(
                        "*".into(),
                        ReferenceKind::Import {
                            module: path,
                            imported: ImportedName::Namespace,
                            local,
                        },
                    );
                }
            }
        }
        "call_expression" => {
            if let Some((qualifier, target)) = arena
                .child_by_field(id, "function")
                .and_then(|f| callee(arena, f))
            {
                push(target, ReferenceKind::Call { qualifier });
            }
        }
        // `Client{...}` and `http.Client{...}` construct a value.
        "composite_literal" => {
            if let Some((qualifier, target)) = arena
                .child_by_field(id, "type")
                .and_then(|t| type_name(arena, t))
            {
                push(target, ReferenceKind::New { qualifier });
            }
        }
        // An embedded struct field or interface promotes the embedded type's
        // methods, like a base class.
        "field_declaration" if arena.child_by_field(id, "name").is_none() => {
            if let Some((_, target)) = arena
                .child_by_field(id, "type")
                .and_then(|t| type_name(arena, t))
            {
                push(target, ReferenceKind::Extends);
            }
        }
        "type_elem"
            if arena
                .parent(id)
                .is_some_and(|p| arena.kind(p) == "interface_type")
                && arena.named_children(id).count() == 1 =>
        {
            if let Some((_, target)) = arena
                .named_children(id)
                .next()
                .and_then(|t| type_name(arena, t))
            {
                push(target, ReferenceKind::Extends);
            }
        }
        "identifier" if is_value_position(arena, id) => {
            if let Some(label) = arena.label(id) {
                push(label.to_string(), ReferenceKind::ValueRef);
            }
        }
        "type_identifier" if is_type_reference(arena, id) => {
            if let Some(label) = arena.label(id)
                && !is_type_parameter(arena, id, label)
            {
                push(
                    label.to_string(),
                    ReferenceKind::TypeRef { qualifier: None },
                );
            }
        }
        "qualified_type" if is_type_reference(arena, id) => {
            let package = arena
                .child_by_field(id, "package")
                .and_then(|p| arena.label(p));
            let name = arena
                .child_by_field(id, "name")
                .and_then(|n| arena.label(n));
            if let (Some(package), Some(name)) = (package, name) {
                push(
                    name.to_string(),
                    ReferenceKind::TypeRef {
                        qualifier: Some(package.to_string()),
                    },
                );
            }
        }
        _ => {}
    }
}

/// A type name used as a type (SPEC §7.3), excluding: a name being declared
/// (`type Order struct`), the name part of `pkg.Order` (reported as a
/// whole), the type of a composite literal (a `New` reference), an embedded
/// field or interface (an `Extends` reference) and a method's receiver
/// type (the method already belongs to it).
fn is_type_reference(arena: &AstArena, id: NodeId) -> bool {
    let Some(parent) = arena.parent(id) else {
        return false;
    };
    let field = arena.node(id).field;
    match arena.kind(parent) {
        "type_spec" | "type_alias" if field == Some("name") => return false,
        "qualified_type" => return false,
        _ => {}
    }
    let mut head = id;
    if arena.kind(parent) == "generic_type" && field == Some("type") {
        head = parent;
    }
    while let Some(p) = arena
        .parent(head)
        .filter(|&p| arena.kind(p) == "pointer_type")
    {
        head = p;
    }
    if let Some(owner) = arena.parent(head) {
        let head_field = arena.node(head).field;
        let excluded = match arena.kind(owner) {
            "composite_literal" => head_field == Some("type"),
            "field_declaration" => {
                head_field == Some("type") && arena.child_by_field(owner, "name").is_none()
            }
            "type_elem" => {
                arena.named_children(owner).count() == 1
                    && arena
                        .parent(owner)
                        .is_some_and(|i| arena.kind(i) == "interface_type")
            }
            _ => false,
        };
        if excluded {
            return false;
        }
    }
    let mut current = arena.parent(id);
    let mut child = id;
    while let Some(node) = current {
        if arena.kind(node) == "method_declaration" {
            return arena.node(child).field != Some("receiver");
        }
        child = node;
        current = arena.parent(node);
    }
    true
}

/// Whether `name` is a type parameter in scope: declared by an enclosing
/// generic function or type (`func Map[K comparable, V any]`,
/// `type List[T any]`), or by the receiver of a method on a generic type
/// (`func (l *List[T]) Push(v T)`).
fn is_type_parameter(arena: &AstArena, id: NodeId, name: &str) -> bool {
    let mut current = arena.parent(id);
    while let Some(node) = current {
        if let Some(params) = arena.child_by_field(node, "type_parameters")
            && arena.named_children(params).any(|decl| {
                arena
                    .children_by_field(decl, "name")
                    .any(|n| arena.label(n) == Some(name))
            })
        {
            return true;
        }
        if arena.kind(node) == "method_declaration"
            && let Some(receiver) = arena.child_by_field(node, "receiver")
        {
            let mut stack = vec![receiver];
            while let Some(n) = stack.pop() {
                // Every name inside the receiver type's `[...]` declares a
                // type parameter (`List[T]`, `Map[K, V]`).
                if arena.kind(n) == "type_arguments" {
                    let mut names = vec![n];
                    while let Some(a) = names.pop() {
                        if arena.kind(a) == "type_identifier" && arena.label(a) == Some(name) {
                            return true;
                        }
                        names.extend(arena.named_children(a));
                    }
                    continue;
                }
                stack.extend(arena.named_children(n));
            }
        }
        current = arena.parent(node);
    }
    false
}

/// The package name an import binds by default: the last path element,
/// skipping a major version element (`gopkg.in/yaml.v3` binds `yaml`,
/// `github.com/a/b/v2` binds `b`). The real name is in the imported
/// package's `package` clause; this is the usual convention.
fn default_package_name(path: &str) -> String {
    let mut elements = path.rsplit('/');
    let mut last = elements.next().unwrap_or(path);
    let is_major = |s: &str| {
        s.strip_prefix('v')
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    };
    if is_major(last)
        && let Some(previous) = elements.next()
    {
        last = previous;
    }
    let last = match last.rsplit_once('.') {
        Some((name, version)) if is_major(version) => name,
        _ => last,
    };
    last.replace('-', "_")
}

fn string_value(arena: &AstArena, id: NodeId) -> String {
    let raw = arena.text(id);
    let decoded = canon::go_string(raw).and_then(|label| {
        label
            .strip_prefix('"')
            .and_then(|l| l.strip_suffix('"'))
            .map(str::to_string)
    });
    decoded.unwrap_or_else(|| raw.trim_matches(['"', '`']).to_string())
}

/// `f`, `pkg.F` or `x.Method` as (qualifier, name).
fn callee(arena: &AstArena, id: NodeId) -> Option<(Option<String>, String)> {
    match arena.kind(id) {
        "identifier" => Some((None, arena.label(id)?.to_string())),
        "selector_expression" => {
            let field = arena.child_by_field(id, "field")?;
            let operand = arena.child_by_field(id, "operand")?;
            Some((
                Some(qualifier_text(arena, operand)),
                arena.label(field)?.to_string(),
            ))
        }
        // `Map[int, string](...)`: an explicit instantiation.
        "index_expression" | "type_instantiation_expression" => {
            let inner = arena
                .child_by_field(id, "operand")
                .or_else(|| arena.child_by_field(id, "type"))?;
            callee(arena, inner)
        }
        _ => None,
    }
}

fn qualifier_text(arena: &AstArena, id: NodeId) -> String {
    match arena.kind(id) {
        "identifier" => arena.label(id).unwrap_or_default().to_string(),
        "selector_expression" => {
            let operand = arena
                .child_by_field(id, "operand")
                .map(|o| qualifier_text(arena, o))
                .unwrap_or_default();
            let field = arena
                .child_by_field(id, "field")
                .and_then(|f| arena.label(f))
                .unwrap_or_default();
            format!("{operand}.{field}")
        }
        "call_expression" => {
            let function = arena
                .child_by_field(id, "function")
                .map(|f| qualifier_text(arena, f))
                .unwrap_or_default();
            format!("{function}()")
        }
        _ => compact_text(arena, id),
    }
}

/// A named type as (package qualifier, name), seeing through `*T` and
/// `T[...]`.
fn type_name(arena: &AstArena, id: NodeId) -> Option<(Option<String>, String)> {
    match arena.kind(id) {
        "type_identifier" => Some((None, arena.label(id)?.to_string())),
        "qualified_type" => {
            let package = arena.child_by_field(id, "package")?;
            let name = arena.child_by_field(id, "name")?;
            Some((
                Some(arena.label(package)?.to_string()),
                arena.label(name)?.to_string(),
            ))
        }
        "generic_type" => type_name(arena, arena.child_by_field(id, "type")?),
        "pointer_type" => type_name(arena, arena.named_children(id).next()?),
        _ => None,
    }
}

/// A name used as a value: a call argument (a callback), a composite literal
/// value or the right side of an assignment.
fn is_value_position(arena: &AstArena, id: NodeId) -> bool {
    let Some(parent) = arena.parent(id) else {
        return false;
    };
    match arena.kind(parent) {
        "argument_list" => true,
        "literal_element" => arena.node(parent).field != Some("key"),
        "expression_list" => {
            arena.node(parent).field == Some("right") || arena.node(parent).field == Some("value")
        }
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// Entry points
// ---------------------------------------------------------------------------

/// `http.HandleFunc("/path", handler)`, `r.GET("/path", handler)` and
/// `c.AddFunc("@every 1m", job)` (robfig/cron).
fn call_entry_point(
    arena: &AstArena,
    call: NodeId,
    owners: &Owners<'_>,
    hints: &mut Vec<EntryPointHint>,
) {
    let Some((Some(qualifier), method)) = arena
        .child_by_field(call, "function")
        .and_then(|f| callee(arena, f))
    else {
        return;
    };
    let Some(args) = arena.child_by_field(call, "arguments") else {
        return;
    };
    let args: Vec<NodeId> = arena.named_children(args).collect();
    if args.len() < 2 {
        return;
    }
    let first = (arena.kind(args[0]) == "string").then(|| string_value(arena, args[0]));
    let kind = if ROUTE_METHODS.contains(&method.as_str())
        && first.as_deref().is_some_and(is_route_pattern)
    {
        EntryPointKind::HttpRoute
    } else if method == "AddFunc" && first.is_some() {
        EntryPointKind::ScheduledJob
    } else {
        return;
    };
    let handler = args[args.len() - 1];
    let symbol = match arena.kind(handler) {
        "identifier" => arena.label(handler).unwrap_or_default().to_string(),
        "func_literal" => owners.name(call),
        _ => return,
    };
    hints.push(EntryPointHint {
        kind,
        symbol,
        line: arena.node(call).span.start_line,
        evidence: format!("{qualifier}.{method}({})", arena.text(args[0])),
    });
}

/// `/users`, or `GET /users/{id}` (Go 1.22 patterns).
fn is_route_pattern(pattern: &str) -> bool {
    let path = pattern.split_once(' ').map_or(pattern, |(method, path)| {
        if method.bytes().all(|b| b.is_ascii_uppercase()) {
            path.trim_start()
        } else {
            pattern
        }
    });
    path.starts_with('/')
}
