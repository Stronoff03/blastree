//! TypeScript, TSX and JavaScript adapter.
//!
//! The three grammars share almost all node kinds, so one adapter serves all
//! of them; only the grammar and the shape of synthetic arrow parameters
//! differ.

use std::collections::BTreeMap;

use tree_sitter::Node;

use super::{
    AtomicLeaf, LanguageAdapter, NodeTreatment, Owners, SyntheticWrap, Unordered, compact_text,
    disambiguate, qualify, type_hash,
};
use crate::{
    canon,
    symbols::{
        EntryPointHint, EntryPointKind, ImportedName, Param, ParamKind, ReferenceKind, Signature,
        SymbolDef, SymbolReference,
    },
    types::{AstArena, LanguageId, NodeId, SemanticRole, TriviaKind},
};

pub(crate) struct EcmaAdapter {
    language: LanguageId,
}

pub(crate) static TYPESCRIPT: EcmaAdapter = EcmaAdapter {
    language: LanguageId::TypeScript,
};
pub(crate) static TSX: EcmaAdapter = EcmaAdapter {
    language: LanguageId::Tsx,
};
pub(crate) static JAVASCRIPT: EcmaAdapter = EcmaAdapter {
    language: LanguageId::JavaScript,
};

/// `x => x` is hashed like `(x) => x` (SPEC §6.2e).
const TS_ARROW_WRAP: SyntheticWrap = SyntheticWrap {
    layers: &[
        ("formal_parameters", Some("parameters")),
        ("required_parameter", None),
    ],
    inner_field: Some("pattern"),
};
const JS_ARROW_WRAP: SyntheticWrap = SyntheticWrap {
    layers: &[("formal_parameters", Some("parameters"))],
    inner_field: None,
};

const DELIMITERS: &[&str] = &[",", ";", "(", ")", "[", "]", "{", "}"];

/// Parents whose children are a list of statements.
const STATEMENT_LISTS: &[&str] = &[
    "program",
    "statement_block",
    "class_body",
    "switch_case",
    "switch_default",
];

const FUNCTION_VALUES: &[&str] = &[
    "arrow_function",
    "function_expression",
    "function",
    "generator_function",
];

const ROUTE_OBJECTS: &[&str] = &["app", "router", "server", "api"];
const ROUTE_METHODS: &[&str] = &[
    "get", "post", "put", "patch", "delete", "all", "use", "route", "head", "options",
];
const NEXT_ROUTE_EXPORTS: &[&str] = &["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];

impl LanguageAdapter for EcmaAdapter {
    fn language(&self) -> LanguageId {
        self.language
    }

    fn tree_sitter_language(&self) -> tree_sitter::Language {
        match self.language {
            LanguageId::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            LanguageId::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
            _ => tree_sitter_javascript::LANGUAGE.into(),
        }
    }

    fn treatment(&self, node: &Node<'_>, source: &[u8]) -> NodeTreatment {
        let kind = node.kind();
        if node.is_extra() && kind.ends_with("comment") {
            return NodeTreatment::Trivia(TriviaKind::Comment);
        }
        if !node.is_named() {
            return if DELIMITERS.contains(&kind) {
                NodeTreatment::Drop
            } else {
                NodeTreatment::Keep
            };
        }
        match kind {
            "string" | "number" | "regex" => NodeTreatment::Atomic,
            "parenthesized_expression" if !keeps_parentheses(node) => NodeTreatment::Unwrap,
            "jsx_text" | "jsx_expression" => match jsx_text_run(node, source) {
                JsxRun::NotText => NodeTreatment::Keep,
                JsxRun::Head(text) if !text.is_empty() => NodeTreatment::Atomic,
                JsxRun::Head(_) | JsxRun::Tail => NodeTreatment::Drop,
            },
            // `new Foo` is `new Foo()` (Prettier adds the parentheses).
            "arguments"
                if node.named_child_count() == 0
                    && node.parent().is_some_and(|p| p.kind() == "new_expression") =>
            {
                NodeTreatment::Drop
            }
            // A stray `;` between statements (Prettier removes it).
            "empty_statement"
                if node
                    .parent()
                    .is_some_and(|p| STATEMENT_LISTS.contains(&p.kind())) =>
            {
                NodeTreatment::Drop
            }
            // `type T = | A | B`: the leading `|` (or `&`) wraps the first
            // member in a union of one.
            "union_type" | "intersection_type" => NodeTreatment::Unwrap,
            _ => NodeTreatment::Keep,
        }
    }

    fn atomic_leaf(
        &self,
        node: &Node<'_>,
        kind: &'static str,
        raw: &str,
        source: &[u8],
    ) -> AtomicLeaf {
        match kind {
            "jsx_text" | "jsx_expression" => AtomicLeaf {
                kind: "jsx_text",
                label: match jsx_text_run(node, source) {
                    JsxRun::Head(text) => text,
                    _ => String::new(),
                },
            },
            "string" => match canon::decode_js_string(raw) {
                Some(value) if is_property_name(node) && canon::is_js_identifier(&value) => {
                    AtomicLeaf {
                        kind: "property_identifier",
                        label: value,
                    }
                }
                Some(value) => AtomicLeaf {
                    kind: "string",
                    label: canon::encode_str(&value),
                },
                None => AtomicLeaf {
                    kind: "string",
                    label: raw.to_string(),
                },
            },
            "number" => AtomicLeaf {
                kind: "number",
                label: canon::js_number(raw),
            },
            _ => AtomicLeaf {
                kind,
                label: raw.to_string(),
            },
        }
    }

    fn synthetic_wrap(&self, node: &Node<'_>, field: Option<&str>) -> Option<SyntheticWrap> {
        let is_bare_arrow_param = field == Some("parameter")
            && node.parent().is_some_and(|p| p.kind() == "arrow_function");
        if !is_bare_arrow_param {
            return None;
        }
        Some(if self.language == LanguageId::JavaScript {
            JS_ARROW_WRAP
        } else {
            TS_ARROW_WRAP
        })
    }

    fn unordered_children(&self, kind: &str) -> Unordered {
        match kind {
            "named_imports" | "export_clause" => Unordered::All,
            _ => Unordered::No,
        }
    }

    fn classify_role(&self, node: &Node<'_>) -> SemanticRole {
        match node.kind() {
            "program" => SemanticRole::Module,
            "function_declaration"
            | "generator_function_declaration"
            | "function_signature"
            | "function_expression"
            | "function"
            | "generator_function"
            | "arrow_function" => SemanticRole::FunctionDef,
            "method_definition" | "method_signature" | "abstract_method_signature" => {
                SemanticRole::MethodDef
            }
            "class_declaration" | "abstract_class_declaration" | "class" => {
                SemanticRole::ClassOrStructDef
            }
            "interface_declaration" => SemanticRole::InterfaceOrTraitDef,
            "type_alias_declaration" | "enum_declaration" => SemanticRole::TypeAliasDef,
            "import_statement" => SemanticRole::ImportDecl,
            "export_statement" => SemanticRole::ExportDecl,
            "call_expression" | "new_expression" => SemanticRole::CallExpr,
            "if_statement" | "else_clause" | "switch_statement" | "switch_case"
            | "switch_default" | "for_statement" | "for_in_statement" | "while_statement"
            | "do_statement" | "try_statement" | "catch_clause" | "finally_clause"
            | "ternary_expression" => SemanticRole::ControlFlow,
            "return_statement" | "throw_statement" | "yield_expression" => {
                SemanticRole::ReturnOrThrow
            }
            "string" | "number" | "regex" | "template_string" | "true" | "false" | "null"
            | "undefined" => SemanticRole::Literal,
            "type_annotation" | "type_arguments" | "type_parameters" => {
                SemanticRole::TypeAnnotation
            }
            _ => SemanticRole::Other,
        }
    }

    fn extract_definitions(&self, arena: &AstArena) -> Vec<SymbolDef> {
        let mut defs = Vec::new();
        collect_definitions(arena, arena.root, &mut Vec::new(), &mut defs);
        merge_overloads(arena, &mut defs);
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
        let owners = Owners::new(arena, defs);
        let mut hints = Vec::new();
        for id in 0..arena.len() as NodeId {
            if arena.kind(id) == "call_expression" {
                call_entry_point(arena, id, &owners, &mut hints);
            }
        }
        let path = arena.file_path.as_str();
        let file_name = path.rsplit('/').next().unwrap_or(path);
        let is_next_app_route =
            file_name.starts_with("route.") && (path.starts_with("app/") || path.contains("/app/"));
        let is_next_pages_api = path.starts_with("pages/api/") || path.contains("/pages/api/");
        for def in defs {
            let next_route = (is_next_app_route
                && def
                    .export_names
                    .iter()
                    .any(|n| NEXT_ROUTE_EXPORTS.contains(&n.as_str())))
                || (is_next_pages_api && def.export_names.iter().any(|n| n == "default"));
            if next_route {
                hints.push(EntryPointHint {
                    kind: EntryPointKind::HttpRoute,
                    symbol: def.qualified_name.clone(),
                    line: def.span.start_line,
                    evidence: "Next.js route handler".to_string(),
                });
            }
        }
        hints.sort_by(|a, b| (a.line, &a.symbol).cmp(&(b.line, &b.symbol)));
        hints
    }
}

/// Parentheses around an optional chain that is itself the object of a
/// member access or call change semantics: `(a?.b).c` is not `a?.b.c`.
/// Where a JSX child stands in a run of adjacent text children.
enum JsxRun {
    NotText,
    /// The first child of a run, with the text of the whole run.
    Head(String),
    /// A later child of a run; the head carries its text.
    Tail,
}

/// JSX children that render as text: text itself, and an expression holding
/// only a string (`{" "}`, which Prettier inserts where it breaks a line).
/// Adjacent pieces form one run, hashed as a single text leaf, so
/// `a <b/>` and `a{" "}` + line break + `<b/>` are the same (SPEC §6.2e).
fn jsx_text_piece(node: &Node<'_>, source: &[u8]) -> Option<String> {
    match node.kind() {
        "jsx_text" => Some(canon::jsx_text(node.utf8_text(source).ok()?)),
        "jsx_expression" if node.named_child_count() == 1 => {
            let inner = node.named_child(0)?;
            if inner.kind() != "string" {
                return None;
            }
            canon::decode_js_string(inner.utf8_text(source).ok()?)
        }
        _ => None,
    }
}

fn jsx_text_run(node: &Node<'_>, source: &[u8]) -> JsxRun {
    let in_children = node
        .parent()
        .is_some_and(|p| matches!(p.kind(), "jsx_element" | "jsx_fragment"));
    let Some(first) = in_children.then(|| jsx_text_piece(node, source)).flatten() else {
        return JsxRun::NotText;
    };
    if node
        .prev_sibling()
        .and_then(|p| jsx_text_piece(&p, source))
        .is_some()
    {
        return JsxRun::Tail;
    }
    let mut text = first;
    let mut next = node.next_sibling();
    while let Some(sibling) = next {
        let Some(piece) = jsx_text_piece(&sibling, source) else {
            break;
        };
        text.push_str(&piece);
        next = sibling.next_sibling();
    }
    JsxRun::Head(text)
}

fn keeps_parentheses(node: &Node<'_>) -> bool {
    let Some(parent) = node.parent() else {
        return false;
    };
    let in_chain_position = match parent.kind() {
        "member_expression" | "subscript_expression" => {
            parent.child_by_field_name("object") == Some(*node)
        }
        "call_expression" => parent.child_by_field_name("function") == Some(*node),
        _ => false,
    };
    if !in_chain_position {
        return false;
    }
    let mut cursor = node.walk();
    let mut current = node.named_children(&mut cursor).find(|c| !c.is_extra());
    while let Some(inner) = current {
        let next_field = match inner.kind() {
            "member_expression" | "subscript_expression" => "object",
            "call_expression" => "function",
            _ => return false,
        };
        if inner.child_by_field_name("optional_chain").is_some() {
            return true;
        }
        let mut walk = inner.walk();
        if inner
            .children(&mut walk)
            .any(|c| c.kind() == "optional_chain")
        {
            return true;
        }
        current = inner.child_by_field_name(next_field);
    }
    false
}

/// True for string literals used as a property or member name.
fn is_property_name(node: &Node<'_>) -> bool {
    let Some(parent) = node.parent() else {
        return false;
    };
    let field = match parent.kind() {
        "pair" | "pair_pattern" => "key",
        "method_definition"
        | "method_signature"
        | "abstract_method_signature"
        | "public_field_definition"
        | "property_signature" => "name",
        "field_definition" => "property",
        _ => return false,
    };
    parent.child_by_field_name(field) == Some(*node)
}

// ---------------------------------------------------------------------------
// Definitions
// ---------------------------------------------------------------------------

fn collect_definitions(
    arena: &AstArena,
    id: NodeId,
    scope: &mut Vec<String>,
    out: &mut Vec<SymbolDef>,
) {
    if let Some((name, role, function)) = definition_at(arena, id) {
        out.push(SymbolDef {
            qualified_name: qualify(scope, &name),
            name: name.clone(),
            role,
            node: id,
            is_exported: false,
            export_names: Vec::new(),
            signature: function.map(|f| signature(arena, f)),
            span: arena.node(id).span,
        });
        if matches!(
            role,
            SemanticRole::InterfaceOrTraitDef | SemanticRole::TypeAliasDef
        ) {
            return;
        }
        scope.push(name);
        for &child in arena.children(id) {
            collect_definitions(arena, child, scope, out);
        }
        scope.pop();
        return;
    }
    for &child in arena.children(id) {
        collect_definitions(arena, child, scope, out);
    }
}

/// Name, role and function-like node (for the signature) of a definition.
fn definition_at(arena: &AstArena, id: NodeId) -> Option<(String, SemanticRole, Option<NodeId>)> {
    let kind = arena.kind(id);
    let parent_kind = arena.parent(id).map(|p| arena.kind(p));
    let name = || {
        arena
            .child_by_field(id, "name")
            .map(|n| member_name(arena, n))
    };
    let default_export = || parent_kind == Some("export_statement");
    match kind {
        "function_declaration" | "generator_function_declaration" | "function_signature" => {
            let name = name().or_else(|| default_export().then(|| "default".to_string()))?;
            Some((name, SemanticRole::FunctionDef, Some(id)))
        }
        "class_declaration" | "abstract_class_declaration" => {
            let name = name().or_else(|| default_export().then(|| "default".to_string()))?;
            Some((name, SemanticRole::ClassOrStructDef, None))
        }
        "class" if default_export() => {
            Some(("default".into(), SemanticRole::ClassOrStructDef, None))
        }
        "arrow_function" | "function_expression" | "function" | "generator_function"
            if default_export() =>
        {
            Some(("default".into(), SemanticRole::FunctionDef, Some(id)))
        }
        "method_definition" | "method_signature" | "abstract_method_signature"
            if parent_kind == Some("class_body") =>
        {
            Some((name()?, SemanticRole::MethodDef, Some(id)))
        }
        "public_field_definition" | "field_definition" => {
            let value = arena.child_by_field(id, "value")?;
            if !FUNCTION_VALUES.contains(&arena.kind(value)) {
                return None;
            }
            let name_node = arena
                .child_by_field(id, "name")
                .or_else(|| arena.child_by_field(id, "property"))?;
            Some((
                member_name(arena, name_node),
                SemanticRole::MethodDef,
                Some(value),
            ))
        }
        "interface_declaration" => Some((name()?, SemanticRole::InterfaceOrTraitDef, None)),
        "type_alias_declaration" | "enum_declaration" => {
            Some((name()?, SemanticRole::TypeAliasDef, None))
        }
        "variable_declarator" => {
            let name_node = arena.child_by_field(id, "name")?;
            if arena.kind(name_node) != "identifier" {
                return None;
            }
            let value = arena.child_by_field(id, "value")?;
            let name = arena.label(name_node)?.to_string();
            match arena.kind(value) {
                k if FUNCTION_VALUES.contains(&k) => {
                    Some((name, SemanticRole::FunctionDef, Some(value)))
                }
                "class" => Some((name, SemanticRole::ClassOrStructDef, None)),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Name of a member: identifiers by label, computed names by canonical text.
fn member_name(arena: &AstArena, id: NodeId) -> String {
    match arena.label(id) {
        Some(label) if arena.children(id).is_empty() => label.to_string(),
        _ => arena.canonical_text(id),
    }
}

fn is_signature_only(arena: &AstArena, def: &SymbolDef) -> bool {
    matches!(
        arena.kind(def.node),
        "function_signature" | "method_signature"
    )
}

/// TS overload signatures merge into the implementation; signatures without
/// an implementation (`declare function`) keep only the first one.
fn merge_overloads(arena: &AstArena, defs: &mut Vec<SymbolDef>) {
    let implemented: std::collections::HashSet<String> = defs
        .iter()
        .filter(|d| !is_signature_only(arena, d))
        .map(|d| d.qualified_name.clone())
        .collect();
    let mut seen_signature = std::collections::HashSet::new();
    defs.retain(|d| {
        !is_signature_only(arena, d)
            || (!implemented.contains(&d.qualified_name)
                && seen_signature.insert(d.qualified_name.clone()))
    });
}

fn apply_exports(arena: &AstArena, defs: &mut [SymbolDef]) {
    // `export function f`, `export const f = ...`, `export default ...`
    for def in defs.iter_mut() {
        if let Some(names) = direct_export_names(arena, def) {
            def.is_exported = true;
            def.export_names = names;
        }
    }

    // `export { a, b as c }`, `export default a`, CommonJS `module.exports`.
    let mut exported: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for &stmt in arena.children(arena.root) {
        match arena.kind(stmt) {
            "export_statement" if arena.child_by_field(stmt, "source").is_none() => {
                local_export_clause(arena, stmt, &mut exported);
            }
            "expression_statement" => commonjs_exports(arena, stmt, &mut exported),
            _ => {}
        }
    }
    for def in defs.iter_mut() {
        if def.qualified_name != def.name {
            continue;
        }
        if let Some(names) = exported.get(&def.name) {
            def.is_exported = true;
            for name in names {
                if !def.export_names.contains(name) {
                    def.export_names.push(name.clone());
                }
            }
        }
    }

    // Public members of exported classes are part of the API.
    let exported_classes: Vec<String> = defs
        .iter()
        .filter(|d| d.is_exported && d.role == SemanticRole::ClassOrStructDef)
        .map(|d| d.qualified_name.clone())
        .collect();
    for def in defs.iter_mut() {
        if def.role != SemanticRole::MethodDef || is_private_member(arena, def) {
            continue;
        }
        if let Some((class, _)) = def.qualified_name.rsplit_once('.')
            && exported_classes.iter().any(|c| c == class)
        {
            def.is_exported = true;
        }
    }
}

fn direct_export_names(arena: &AstArena, def: &SymbolDef) -> Option<Vec<String>> {
    let mut holder = arena.parent(def.node)?;
    if arena.kind(def.node) == "variable_declarator" {
        holder = arena.parent(holder)?;
    }
    if arena.kind(holder) != "export_statement" || arena.parent(holder) != Some(arena.root) {
        return None;
    }
    if arena.has_token(holder, "default") {
        Some(vec!["default".to_string()])
    } else {
        Some(vec![def.name.clone()])
    }
}

fn local_export_clause(
    arena: &AstArena,
    stmt: NodeId,
    exported: &mut BTreeMap<String, Vec<String>>,
) {
    if arena.has_token(stmt, "default") {
        if let Some(value) = arena.child_by_field(stmt, "value")
            && arena.kind(value) == "identifier"
            && let Some(name) = arena.label(value)
        {
            exported
                .entry(name.to_string())
                .or_default()
                .push("default".into());
        }
        return;
    }
    for clause in arena
        .named_children(stmt)
        .filter(|&c| arena.kind(c) == "export_clause")
    {
        for spec in arena.named_children(clause) {
            let Some(name) = arena
                .child_by_field(spec, "name")
                .and_then(|n| arena.label(n))
            else {
                continue;
            };
            let alias = arena
                .child_by_field(spec, "alias")
                .and_then(|a| arena.label(a))
                .unwrap_or(name);
            exported
                .entry(name.to_string())
                .or_default()
                .push(alias.to_string());
        }
    }
}

fn commonjs_exports(arena: &AstArena, stmt: NodeId, exported: &mut BTreeMap<String, Vec<String>>) {
    let Some(assign) = arena
        .named_children(stmt)
        .find(|&c| arena.kind(c) == "assignment_expression")
    else {
        return;
    };
    let (Some(left), Some(right)) = (
        arena.child_by_field(assign, "left"),
        arena.child_by_field(assign, "right"),
    ) else {
        return;
    };
    let target = compact_text(arena, left);
    let right_name = || {
        (arena.kind(right) == "identifier")
            .then(|| arena.label(right))
            .flatten()
    };
    if target == "module.exports" {
        if let Some(name) = right_name() {
            exported
                .entry(name.to_string())
                .or_default()
                .push("default".into());
        } else if arena.kind(right) == "object" {
            for prop in arena.named_children(right) {
                match arena.kind(prop) {
                    "shorthand_property_identifier" => {
                        if let Some(name) = arena.label(prop) {
                            exported
                                .entry(name.to_string())
                                .or_default()
                                .push(name.to_string());
                        }
                    }
                    "pair" => {
                        let key = arena
                            .child_by_field(prop, "key")
                            .and_then(|k| arena.label(k));
                        let value = arena.child_by_field(prop, "value");
                        if let (Some(key), Some(value)) = (key, value)
                            && let (Some(name), "identifier") =
                                (arena.label(value), arena.kind(value))
                        {
                            exported
                                .entry(name.to_string())
                                .or_default()
                                .push(key.to_string());
                        }
                    }
                    _ => {}
                }
            }
        }
    } else if let Some(export_name) = target
        .strip_prefix("module.exports.")
        .or_else(|| target.strip_prefix("exports."))
        && let Some(name) = right_name()
    {
        exported
            .entry(name.to_string())
            .or_default()
            .push(export_name.to_string());
    }
}

fn is_private_member(arena: &AstArena, def: &SymbolDef) -> bool {
    def.name.starts_with('#')
        || arena.named_children(def.node).any(|c| {
            arena.kind(c) == "accessibility_modifier"
                && matches!(arena.canonical_text(c).as_str(), "private" | "protected")
        })
}

// ---------------------------------------------------------------------------
// Signatures
// ---------------------------------------------------------------------------

fn signature(arena: &AstArena, function: NodeId) -> Signature {
    let params = arena
        .child_by_field(function, "parameters")
        .map(|list| {
            arena
                .named_children(list)
                .filter_map(|p| param(arena, p))
                .collect()
        })
        .unwrap_or_default();
    let return_type = arena.child_by_field(function, "return_type");
    Signature {
        params,
        return_type: return_type.map(|t| type_text(arena, t)),
        return_type_hash: return_type.map(|t| type_hash(arena, t)),
        is_async: arena.has_token(function, "async"),
        is_generator: arena.kind(function).contains("generator") || arena.has_token(function, "*"),
    }
}

fn param(arena: &AstArena, id: NodeId) -> Option<Param> {
    let simple = |name: String, kind: ParamKind, optional: bool| Param {
        name,
        kind,
        optional,
        type_text: None,
        type_hash: None,
    };
    match arena.kind(id) {
        "required_parameter" | "optional_parameter" => {
            let pattern = arena.child_by_field(id, "pattern")?;
            let (name, kind) = if arena.kind(pattern) == "rest_pattern" {
                (rest_name(arena, pattern), ParamKind::Rest)
            } else {
                (arena.canonical_text(pattern), ParamKind::Positional)
            };
            Some(Param {
                name,
                kind,
                optional: arena.kind(id) == "optional_parameter"
                    || arena.child_by_field(id, "value").is_some(),
                type_text: arena
                    .child_by_field(id, "type")
                    .map(|t| type_text(arena, t)),
                type_hash: arena
                    .child_by_field(id, "type")
                    .map(|t| type_hash(arena, t)),
            })
        }
        "identifier" => Some(simple(
            arena.label(id)?.to_string(),
            ParamKind::Positional,
            false,
        )),
        "assignment_pattern" => {
            let left = arena.child_by_field(id, "left")?;
            Some(simple(
                arena.canonical_text(left),
                ParamKind::Positional,
                true,
            ))
        }
        "rest_pattern" => Some(simple(rest_name(arena, id), ParamKind::Rest, false)),
        "object_pattern" | "array_pattern" => Some(simple(
            arena.canonical_text(id),
            ParamKind::Positional,
            false,
        )),
        _ => None,
    }
}

fn rest_name(arena: &AstArena, rest: NodeId) -> String {
    arena
        .named_children(rest)
        .next()
        .map(|n| arena.canonical_text(n))
        .unwrap_or_default()
}

/// Formatting-free text of a type annotation without its leading `:`.
fn type_text(arena: &AstArena, id: NodeId) -> String {
    if arena.kind(id) == "type_annotation" {
        arena
            .named_children(id)
            .map(|c| compact_text(arena, c))
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        compact_text(arena, id)
    }
}

/// `default` in an import or export specifier is the default export.
fn specifier_name(name: &str) -> ImportedName {
    if name == "default" {
        ImportedName::Default
    } else {
        ImportedName::Named(name.into())
    }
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
    let parent_kind = arena.parent(id).map(|p| arena.kind(p));
    match arena.kind(id) {
        "import_statement" => {
            for (target, kind) in import_references(arena, id) {
                push(target, kind);
            }
        }
        "export_statement" => {
            for (target, kind) in reexport_references(arena, id) {
                push(target, kind);
            }
        }
        "call_expression" if parent_kind != Some("decorator") => {
            let Some(function) = arena.child_by_field(id, "function") else {
                return;
            };
            if arena.kind(function) == "identifier" && arena.label(function) == Some("require") {
                if let Some(module) = first_string_argument(arena, id) {
                    let local = arena
                        .parent(id)
                        .filter(|&p| arena.kind(p) == "variable_declarator")
                        .and_then(|p| arena.child_by_field(p, "name"))
                        .and_then(|n| arena.label(n))
                        .unwrap_or_default()
                        .to_string();
                    push(
                        "*".into(),
                        ReferenceKind::Import {
                            module,
                            imported: ImportedName::Namespace,
                            local,
                        },
                    );
                }
                return;
            }
            if let Some((qualifier, target)) = callee(arena, function) {
                push(target, ReferenceKind::Call { qualifier });
            }
        }
        "new_expression" => {
            if let Some((qualifier, target)) = arena
                .child_by_field(id, "constructor")
                .and_then(|c| callee(arena, c))
            {
                push(target, ReferenceKind::New { qualifier });
            }
        }
        "jsx_opening_element" | "jsx_self_closing_element" => {
            let Some(name) = arena.child_by_field(id, "name") else {
                return;
            };
            if let Some((qualifier, target)) = callee(arena, name) {
                // Lowercase names are intrinsic elements such as `div`.
                if qualifier.is_some() || target.starts_with(|c: char| c.is_uppercase()) {
                    push(target, ReferenceKind::JsxElement { qualifier });
                }
            }
        }
        "decorator" => {
            let Some(expr) = arena.named_children(id).next() else {
                return;
            };
            let head = if arena.kind(expr) == "call_expression" {
                arena.child_by_field(expr, "function")
            } else {
                Some(expr)
            };
            if let Some((qualifier, target)) = head.and_then(|h| callee(arena, h)) {
                push(target, ReferenceKind::Decorator { qualifier });
            }
        }
        "extends_clause" => {
            for value in arena.children_by_field(id, "value") {
                if let Some((_, target)) = callee(arena, value) {
                    push(target, ReferenceKind::Extends);
                }
            }
        }
        "implements_clause" | "extends_type_clause" => {
            for ty in arena.named_children(id) {
                if let Some(target) = type_name(arena, ty) {
                    push(target, ReferenceKind::Extends);
                }
            }
        }
        "identifier" if is_value_position(arena, id) => {
            if let Some(label) = arena.label(id) {
                push(label.to_string(), ReferenceKind::ValueRef);
            }
        }
        "shorthand_property_identifier" if parent_kind == Some("object") => {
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
        "nested_type_identifier" if is_type_reference(arena, id) => {
            let module = arena.child_by_field(id, "module");
            let name = arena
                .child_by_field(id, "name")
                .and_then(|n| arena.label(n));
            if let (Some(module), Some(name)) = (module, name) {
                push(
                    name.to_string(),
                    ReferenceKind::TypeRef {
                        qualifier: Some(dotted_name(arena, module)),
                    },
                );
            }
        }
        _ => {}
    }
}

/// A type name in a type position (SPEC §7.3): not a name being declared
/// (`interface Order`, `<T>`, `infer U`, `[K in keyof T]`), not the name part
/// of `ns.Order` (reported as a whole), and not the head type of an
/// `implements` or interface `extends` clause, which is an `Extends`
/// reference.
fn is_type_reference(arena: &AstArena, id: NodeId) -> bool {
    let Some(parent) = arena.parent(id) else {
        return false;
    };
    let is_name = arena.node(id).field == Some("name");
    let declared = match arena.kind(parent) {
        "class_declaration"
        | "abstract_class_declaration"
        | "class"
        | "interface_declaration"
        | "type_alias_declaration"
        | "type_parameter"
        | "mapped_type_clause" => is_name,
        "infer_type" | "nested_type_identifier" => true,
        _ => false,
    };
    if declared {
        return false;
    }
    let head = if arena.kind(parent) == "generic_type" && is_name {
        parent
    } else {
        id
    };
    !matches!(
        arena.parent(head).map(|p| arena.kind(p)),
        Some("implements_clause" | "extends_type_clause")
    )
}

/// Whether `name` at `id` is a type parameter in scope: declared by an
/// enclosing generic (`function f<T>`, `class C<T>`, `type A<T>`...), by
/// a mapped type (`[K in keyof T]`) or by `infer` in the `extends` part of
/// an enclosing conditional type.
fn is_type_parameter(arena: &AstArena, id: NodeId, name: &str) -> bool {
    let label_is = |n: Option<NodeId>| n.and_then(|n| arena.label(n)) == Some(name);
    let mut current = arena.parent(id);
    while let Some(node) = current {
        if let Some(params) = arena.child_by_field(node, "type_parameters")
            && arena.named_children(params).any(|p| {
                arena.kind(p) == "type_parameter" && label_is(arena.child_by_field(p, "name"))
            })
        {
            return true;
        }
        let declares = match arena.kind(node) {
            "index_signature" => arena.named_children(node).any(|c| {
                arena.kind(c) == "mapped_type_clause" && label_is(arena.child_by_field(c, "name"))
            }),
            "conditional_type" => arena
                .child_by_field(node, "right")
                .is_some_and(|right| infers(arena, right, name)),
            _ => false,
        };
        if declares {
            return true;
        }
        current = arena.parent(node);
    }
    false
}

/// Whether the type at `root` contains `infer <name>`.
fn infers(arena: &AstArena, root: NodeId, name: &str) -> bool {
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if arena.kind(node) == "infer_type"
            && arena
                .named_children(node)
                .any(|c| arena.kind(c) == "type_identifier" && arena.label(c) == Some(name))
        {
            return true;
        }
        stack.extend(arena.named_children(node));
    }
    false
}

/// `a.b.c` from an `identifier` or a `nested_identifier`.
fn dotted_name(arena: &AstArena, id: NodeId) -> String {
    match arena.kind(id) {
        "nested_identifier" | "member_expression" => {
            let object = arena
                .child_by_field(id, "object")
                .map(|o| dotted_name(arena, o))
                .unwrap_or_default();
            let property = arena
                .child_by_field(id, "property")
                .and_then(|p| arena.label(p))
                .unwrap_or_default();
            format!("{object}.{property}")
        }
        _ => arena.label(id).unwrap_or_default().to_string(),
    }
}

fn import_references(arena: &AstArena, id: NodeId) -> Vec<(String, ReferenceKind)> {
    let Some(module) = arena
        .child_by_field(id, "source")
        .map(|s| string_value(arena, s))
    else {
        return Vec::new();
    };
    let import = |imported: ImportedName, local: &str| ReferenceKind::Import {
        module: module.clone(),
        imported,
        local: local.to_string(),
    };
    let Some(clause) = arena
        .named_children(id)
        .find(|&c| arena.kind(c) == "import_clause")
    else {
        return vec![(String::new(), import(ImportedName::SideEffect, ""))];
    };
    let mut out = Vec::new();
    for part in arena.named_children(clause) {
        match arena.kind(part) {
            "identifier" => {
                if let Some(local) = arena.label(part) {
                    out.push(("default".into(), import(ImportedName::Default, local)));
                }
            }
            "namespace_import" => {
                if let Some(local) = arena.named_children(part).find_map(|n| arena.label(n)) {
                    out.push(("*".into(), import(ImportedName::Namespace, local)));
                }
            }
            "named_imports" => {
                for spec in arena.named_children(part) {
                    let Some(name) = arena
                        .child_by_field(spec, "name")
                        .and_then(|n| arena.label(n))
                    else {
                        continue;
                    };
                    let local = arena
                        .child_by_field(spec, "alias")
                        .and_then(|a| arena.label(a))
                        .unwrap_or(name);
                    out.push((name.to_string(), import(specifier_name(name), local)));
                }
            }
            _ => {}
        }
    }
    out
}

fn reexport_references(arena: &AstArena, id: NodeId) -> Vec<(String, ReferenceKind)> {
    let Some(module) = arena
        .child_by_field(id, "source")
        .map(|s| string_value(arena, s))
    else {
        return Vec::new();
    };
    let reexport = |imported: ImportedName, exported: &str| ReferenceKind::ReExport {
        module: module.clone(),
        imported,
        exported: exported.to_string(),
    };
    if let Some(clause) = arena
        .named_children(id)
        .find(|&c| arena.kind(c) == "export_clause")
    {
        return arena
            .named_children(clause)
            .filter_map(|spec| {
                let name = arena
                    .child_by_field(spec, "name")
                    .and_then(|n| arena.label(n))?;
                let alias = arena
                    .child_by_field(spec, "alias")
                    .and_then(|a| arena.label(a))
                    .unwrap_or(name);
                Some((name.to_string(), reexport(specifier_name(name), alias)))
            })
            .collect();
    }
    let exported = arena
        .named_children(id)
        .find(|&c| arena.kind(c) == "namespace_export")
        .and_then(|ns| arena.named_children(ns).find_map(|n| arena.label(n)))
        .unwrap_or("*");
    vec![("*".into(), reexport(ImportedName::Namespace, exported))]
}

/// `(qualifier, name)` of a callee: `f` -> `(None, "f")`,
/// `this.svc.run` -> `(Some("this.svc"), "run")`.
fn callee(arena: &AstArena, id: NodeId) -> Option<(Option<String>, String)> {
    match arena.kind(id) {
        "identifier" | "type_identifier" => Some((None, arena.label(id)?.to_string())),
        "member_expression" => {
            let property = arena.child_by_field(id, "property")?;
            let object = arena.child_by_field(id, "object")?;
            Some((
                Some(qualifier_text(arena, object)),
                arena.label(property)?.to_string(),
            ))
        }
        _ => None,
    }
}

fn qualifier_text(arena: &AstArena, id: NodeId) -> String {
    match arena.kind(id) {
        "identifier" | "property_identifier" | "private_property_identifier" | "this" | "super" => {
            arena.label(id).unwrap_or_default().to_string()
        }
        "member_expression" => {
            let object = arena
                .child_by_field(id, "object")
                .map(|o| qualifier_text(arena, o))
                .unwrap_or_default();
            let property = arena
                .child_by_field(id, "property")
                .and_then(|p| arena.label(p))
                .unwrap_or_default();
            format!("{object}.{property}")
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

fn type_name(arena: &AstArena, id: NodeId) -> Option<String> {
    match arena.kind(id) {
        "type_identifier" | "identifier" => Some(arena.label(id)?.to_string()),
        "generic_type" => type_name(arena, arena.child_by_field(id, "name")?),
        "nested_type_identifier" | "member_expression" => {
            let last = *arena.named_children(id).collect::<Vec<_>>().last()?;
            type_name(arena, last)
        }
        _ => None,
    }
}

fn is_value_position(arena: &AstArena, id: NodeId) -> bool {
    let Some(parent) = arena.parent(id) else {
        return false;
    };
    let field = arena.node(id).field;
    match arena.kind(parent) {
        "arguments" | "jsx_expression" => true,
        "pair" | "variable_declarator" => field == Some("value"),
        "assignment_expression" => field == Some("right"),
        _ => false,
    }
}

fn string_value(arena: &AstArena, id: NodeId) -> String {
    let raw = arena.text(id);
    canon::decode_js_string(raw).unwrap_or_else(|| raw.trim_matches(['\'', '"']).to_string())
}

fn first_string_argument(arena: &AstArena, call: NodeId) -> Option<String> {
    let args = arena.child_by_field(call, "arguments")?;
    let first = arena.named_children(args).next()?;
    (arena.kind(first) == "string").then(|| string_value(arena, first))
}

// ---------------------------------------------------------------------------
// Entry points
// ---------------------------------------------------------------------------

/// `app.get("/path", handler)` and `cron.schedule(expr, handler)`.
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
    let object = qualifier.rsplit('.').next().unwrap_or(&qualifier);
    let Some(args) = arena.child_by_field(call, "arguments") else {
        return;
    };
    let args: Vec<NodeId> = arena.named_children(args).collect();
    let (kind, evidence) =
        if ROUTE_OBJECTS.contains(&object) && ROUTE_METHODS.contains(&method.as_str()) {
            let Some(&path) = args.first().filter(|&&a| arena.kind(a) == "string") else {
                return;
            };
            (
                EntryPointKind::HttpRoute,
                format!("{qualifier}.{method}({})", arena.text(path)),
            )
        } else if object == "cron" && method == "schedule" {
            (
                EntryPointKind::ScheduledJob,
                format!("{qualifier}.{method}"),
            )
        } else {
            return;
        };
    let Some(&handler) = args.last() else {
        return;
    };
    let symbol = match arena.kind(handler) {
        "identifier" => arena.label(handler).unwrap_or_default().to_string(),
        k if FUNCTION_VALUES.contains(&k) => owners.name(call),
        _ => return,
    };
    hints.push(EntryPointHint {
        kind,
        symbol,
        line: arena.node(call).span.start_line,
        evidence,
    });
}
