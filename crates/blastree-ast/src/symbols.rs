//! Symbol definitions, references, signatures and entry point hints
//! (SPEC §5.2, §5.3, §7.6).

use serde::{Deserialize, Serialize};

use crate::types::{Hash32, NodeId, SemanticRole, Span};

/// Qualified name used for code that is not inside any definition.
pub const MODULE_SYMBOL: &str = "<module>";

/// A function, method, class, interface or type definition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SymbolDef {
    /// Name that is unique within the file: `PriceCalc.apply`, `outer.inner`.
    pub qualified_name: String,
    /// Last segment of the qualified name.
    pub name: String,
    pub role: SemanticRole,
    /// The definition node (for Python decorated definitions, the
    /// `decorated_definition` node, so decorators belong to the definition).
    pub node: NodeId,
    pub is_exported: bool,
    /// Names under which the symbol is visible outside the module, such as
    /// `default` or `b` for `export { a as b }`.
    pub export_names: Vec<String>,
    pub signature: Option<Signature>,
    pub span: Span,
}

/// What an import binds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "type", content = "name")]
pub enum ImportedName {
    /// `import { a }`, `from m import a`.
    Named(String),
    /// `import a from "m"`.
    Default,
    /// `import * as ns`, `import pkg.mod as m`, `from m import *`.
    Namespace,
    /// `import "./polyfill"`.
    SideEffect,
}

/// The kind of a reference (SPEC §5.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "type")]
pub enum ReferenceKind {
    Import {
        module: String,
        imported: ImportedName,
        local: String,
    },
    ReExport {
        module: String,
        imported: ImportedName,
        exported: String,
    },
    /// `f()` or `service.process()` (qualifier `service`).
    Call { qualifier: Option<String> },
    /// `new Foo()`.
    New { qualifier: Option<String> },
    /// `<PriceTag />` or `<Ui.Button />` (qualifier `Ui`).
    JsxElement { qualifier: Option<String> },
    /// `@decorator` or `@app.get("/x")` (qualifier `app`).
    Decorator { qualifier: Option<String> },
    /// A name used as a value, e.g. a callback: `app.get("/x", handler)`.
    ValueRef,
    /// `class A extends B`, `implements I`, `class A(B)`.
    Extends,
    /// TS: a type name used in a type position, e.g. `x: Order`,
    /// `Promise<Order>`, `as Order`, or `ns.Order` (qualifier `ns`).
    TypeRef { qualifier: Option<String> },
}

/// One reference from a symbol to a name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SymbolReference {
    /// Qualified name of the enclosing definition, or [`MODULE_SYMBOL`].
    pub from_symbol: String,
    /// Last segment of the referenced name as written. For imports, the
    /// imported name (`default`, `*` for namespaces, empty for side effects).
    pub target: String,
    pub kind: ReferenceKind,
    pub span: Span,
}

/// A function or method signature (SPEC §5.3).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Signature {
    pub params: Vec<Param>,
    /// Type text, for messages.
    pub return_type: Option<String>,
    /// Subtree hash of the return type: compared instead of the text, so
    /// `{a: T, b: U}` and `{ a: T; b: U }` are the same type.
    pub return_type_hash: Option<Hash32>,
    pub is_async: bool,
    pub is_generator: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Param {
    pub name: String,
    pub kind: ParamKind,
    /// Has a default value or is marked optional with `?`.
    pub optional: bool,
    /// Type text, for messages.
    pub type_text: Option<String>,
    /// Subtree hash of the type, compared instead of the text.
    pub type_hash: Option<Hash32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParamKind {
    /// TS/JS parameters; Python parameters passable by position or keyword.
    Positional,
    /// Python parameters before `/`.
    PositionalOnly,
    /// Python parameters after `*` or `*args`.
    KeywordOnly,
    /// `...args`, `*args`.
    Rest,
    /// `**kwargs`.
    KeywordRest,
}

/// Kinds of entry point (SPEC §7.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryPointKind {
    HttpRoute,
    Main,
    ScheduledJob,
    PublicPackageExport,
    Configured,
}

/// A language-level hint that a symbol is an entry point.
///
/// `symbol` is either a qualified name defined in this file or a local name
/// bound by an import (e.g. an imported route handler); the call graph
/// resolves it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntryPointHint {
    pub kind: EntryPointKind,
    pub symbol: String,
    pub line: u32,
    /// Short description of what triggered the hint, e.g. `@app.get`.
    pub evidence: String,
}
