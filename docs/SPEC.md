# Blastree — AST-Based Semantic Diff and Blast Radius Engine

**Technical Architecture and Implementation Specification — Version 1.0 (revised)**

## 0. About This Document

This document is the reviewed version of the first draft specification (`semantic_diff_engine_spec.md`), with its errors corrected and its gaps filled. The Turkish copy is kept as [`SPEC.tr.md`](SPEC.tr.md); section numbers are the same in both.

- Rust types, traits, CLI flags and JSON field names are code and appear as written.
- Requirement levels: **required**, **recommended**, **optional**.
- Every change from the draft is listed in [Appendix A](#appendix-a-changes-from-the-draft-specification).

---

## 1. Vision and Problem

### 1.1. Problem

A traditional `git diff` (the Myers and Patience line algorithms) treats code as plain text, not as a program. In large refactors, automatic formatting, or the wide pull requests that AI coding agents produce:

- Moving a function within a file or between files shows up as hundreds of deleted and added lines.
- Changes to comments, indentation, line breaks, quote and comma style, and import order hide the real logic changes.
- A reviewer cannot see at a glance which services, API endpoints or tests in the rest of the project a changed function affects.

### 1.2. Goal

**Blastree**: an analysis engine based on **Rust + Tree-sitter** that compares code through the structural tree the compiler sees (the AST), classifies changes by their meaning, and computes each change's blast radius across the project. It is **100% deterministic** and uses no AI.

Deterministic means that the same input (the same repository contents, revisions and configuration) produces **byte-for-byte identical** output on every machine and operating system (see §11.1).

### 1.3. Deliverables

1. **Local CLI tool (`blastree`):** Produces a semantic diff and blast radius report between two files, two commits, or the current working tree. Formats: terminal, JSON, Markdown, SARIF 2.1.0.
2. **GitHub Action:** Runs whenever a pull request is opened or updated. It posts an idempotent summary comment (a rerun updates the existing comment), adds **check run annotations** to the relevant lines in the **Files changed** view, and can optionally act as a CI gate that blocks the merge.
3. **WebAssembly bridge and browser extension (Phase 6, optional):** The same Rust core compiled to WebAssembly and run in the side panel of a personal-use Chrome extension; semantic diff only, no server (§10.8).

### 1.4. Non-goals

- No type checking; neither the TypeScript compiler nor mypy is run.
- Code is never compiled and **never executed**; it is only parsed.
- Dynamic dispatch (e.g. `obj.run()`) is not resolved with certainty; such edges are labelled with `Heuristic` confidence.
- External dependencies (`node_modules`, site-packages) are not analyzed; only the repository's own code is indexed.

---

## 2. Terms

| Term | Meaning |
| :--- | :--- |
| **base / head** | The old and new revisions being compared. In a pull request, base is the target branch and head is the last commit of the pull request branch. |
| **merge-base** | `git merge-base base head`. The comparison always runs over `merge-base..head` (the three-dot diff semantics of GitHub's "Files changed"). |
| **Symbol** | A function, method, class, interface or type definition, or a file's module-level code (`<module>`). |
| **Qualified name** | The name that makes a symbol unique within its file: `PriceCalc.apply`, `outer.inner`, `<module>`. |
| **Change** | One `SemanticChange` record, aggregated at the symbol level. |
| **Seed** | A change of category `Behavioral` or `BreakingApi`, where the blast radius search starts. |
| **Definitely affected** | A caller linked to a seed by `Exact` or `SameModule` edges. |
| **Possibly affected** | A caller whose chain contains at least one `Heuristic` edge. |
| **Entry point** | An HTTP route, CLI/main, scheduled job, or the package's public API (see §7.6). |
| **Dangling reference** | An import or call, still present in head, that points to a symbol that no longer exists (deleted, moved or renamed). |

---

## 3. System Architecture and Data Flow

The system is a loosely coupled six-stage pipeline:

```text
 ┌──────────────┐   file list, base/head contents, rename pairs
 │ 1. Git ingest │──────────────────────────────────────────────┐
 └──────────────┘                                               ▼
 ┌────────────────────────────┐   AstArena (base + head)   ┌──────────────────────┐
 │ 2. Parse + canonicalize    │──────────────────────────▶ │ 3. Tree matching (4) │
 └────────────────────────────┘                             └─────────┬────────────┘
            │ whole head tree                                         │ mapping
            ▼                                                         ▼
 ┌────────────────────────────┐   seeds       ┌──────────────────────────────────────┐
 │ 5. Call graph + blast      │◀──────────────│ 4. Actions + aggregation + classify  │
 │    radius + risk score     │               └──────────────────────────────────────┘
 └─────────────┬──────────────┘
               ▼
 ┌──────────────────────────────────────────────────────────────┐
 │ 6. Reporting: terminal / JSON / Markdown / SARIF / check run │
 └──────────────────────────────────────────────────────────────┘
```

1. **Git ingest (`blastree-git`):** Computes the merge base; lists the changed files with rename detection; reads into memory the base and head contents of the changed files and, for the call graph, the contents of every supported file in the head tree. The file policy (§6.1) is applied here.
2. **Parse and canonicalize (`blastree-ast`):** Parses, in parallel, the base and head versions of the changed files and (once) the unchanged files in head, producing canonical IR trees (`AstArena`).
3. **Tree matching (`blastree-diff`):** Four-phase matching: top-down within a file → one-to-one moves across the pull request → bottom-up plus recovery within a file → similarity-based moves across the pull request (§6.4).
4. **Actions, aggregation and classification (`blastree-diff`):** Derives insert, delete, update and move actions from the node-level mapping, aggregates them at the symbol level, and assigns each change one of four categories.
5. **Call graph and blast radius (`blastree-graph`):** Builds the confidence-labelled call graph from the head tree, adds ghost nodes for deleted symbols, runs a reverse BFS from the seeds and computes the risk score.
6. **Reporting (`blastree-report` + `blastree-cli`):** Turns the result into a terminal table, JSON, a Markdown pull request comment, SARIF 2.1.0 and GitHub check run annotations.

---

## 4. Rust Workspace and Crate Architecture

### 4.1. Directory Layout

```text
blastree/
├── Cargo.toml                  # Workspace definition, shared dependency versions and lints
├── rust-toolchain.toml         # stable + rustfmt + clippy
├── action.yml                  # Composite GitHub Action (Phase 5)
├── .github/workflows/          # ci.yml, release.yml, blastree.yml
├── docs/
│   ├── SPEC.md                 # This document
│   └── SPEC.tr.md              # Turkish copy
├── crates/
│   ├── blastree-ast/           # Tree-sitter wrapper, language adapters, canonicalization, hashing
│   ├── blastree-diff/          # 4-phase matching, actions, aggregation, classification
│   ├── blastree-graph/         # Module resolution, call graph, blast radius, risk score
│   ├── blastree-git/           # git CLI backend, file reading, file policy
│   ├── blastree-report/        # Terminal, JSON, Markdown, SARIF, annotation payloads
│   ├── blastree-engine/        # Orchestration: files in memory → AnalysisReport (no I/O)
│   ├── blastree-cli/           # The `blastree` binary; integration tests: tests/
│   └── blastree-wasm/          # (Phase 6) wasm-bindgen export layer
├── extension/                  # (Phase 6) Manifest V3 browser extension; tests: extension/test/
├── scripts/                    # install.sh (Action), build-extension.mjs (WASM build)
└── tests/
    └── fixtures/               # Test data (not code): scenario repositories and file pairs
```

> **Note:** Cargo does not compile the `tests/` directory at the workspace root (the root is not a package). Integration and snapshot tests therefore live in `crates/blastree-cli/tests/` (and in the `tests/` directories of the other crates); the root `tests/fixtures/` holds data only.

### 4.2. Crate Responsibilities and Dependencies

| Crate | Responsibility | Main dependencies | WASM-compatible |
| :--- | :--- | :--- | :--- |
| `blastree-ast` | Language selection, parsing, IR construction, canonicalization, Merkle hashing, symbol/reference/signature extraction, file policy (pure functions) | `tree-sitter`, `tree-sitter-typescript`, `tree-sitter-javascript`, `tree-sitter-python`, `blake3`, `serde` | Yes* |
| `blastree-diff` | Matching, action derivation, symbol aggregation, classification, line attribution | `blastree-ast`, `similar`, `blake3`, `serde` | Yes* |
| `blastree-graph` | Module resolution, graph with `EdgeConfidence` labels, ghost nodes, reverse BFS, risk score | `blastree-ast`, `blastree-diff`, `globset`, `serde`, `serde_json`, `rayon` (optional `parallel` feature) | Yes* (`--no-default-features`) |
| `blastree-git` | git CLI calls, merge base, rename detection, reading contents, working tree mode | `globset` (+ `std::process`) | No |
| `blastree-report` | Terminal, JSON, Markdown, SARIF 2.1.0, check run annotation payloads | `blastree-ast`, `blastree-diff`, `blastree-graph`, `serde`, `serde_json` | Yes |
| `blastree-engine` | Orchestration: file policy, parsing, diff, graph, statistics → `AnalysisReport`; never touches the file system | `blastree-ast`, `blastree-diff`, `blastree-graph`, `blastree-report`, `similar` (line counts), `rayon` (optional `parallel` feature) | Yes* (`--no-default-features`) |
| `blastree-cli` | `clap` interface, configuration, engine input from a git snapshot, GitHub API, exit codes | All crates (`blastree-engine` with `parallel`), `clap`, `toml`, `serde`, `serde_json`, `ureq` (rustls + ring, webpki roots) | No |
| `blastree-wasm` | JSON-in, JSON-out binding for the browser extension (`analyze`, `analyzable`, `version`) | `blastree-engine` (not parallel), `blastree-report`, `serde`, `serde_json`, `wasm-bindgen` | Yes* |

\* The tree-sitter core and grammars are C code. Compiling them for `wasm32-unknown-unknown` needs clang with the wasm target. The Phase 6 spike confirmed this. On that target the tree-sitter core compiles its own small libc subset, but the grammar crates' `build.rs` files cannot find `<stdlib.h>`. `scripts/build-extension.mjs` therefore adds the `wasm/include` headers of the `tree-sitter-language` crate through `CFLAGS_wasm32_unknown_unknown`. The resulting module has no unresolved C symbols; its only imports are wasm-bindgen's.

**Technology decisions (different from the draft):**

- **git CLI** (instead of `git2`/`gix`): no C dependency, already on GitHub runners, the same rename semantics as GitHub. It is abstracted behind a `GitBackend` trait, so moving to `gix` later stays possible.
- **`ureq`** (instead of `octocrab` + `tokio`): the Action mode makes only a few API calls in total; an async runtime is unnecessary and the binary is smaller.
- **Plain `std::fmt`** (instead of `handlebars`): deterministic, snapshot-testable Markdown without a template engine.

### 4.3. Architecture Rules (required)

1. `blastree-ast`, `blastree-diff`, `blastree-graph`, `blastree-report` and `blastree-engine` **never** access the file system (`std::fs`), the network or environment variables; they take all input in memory (`&str` / `&[u8]` / options structs). Scanning files and handling `.gitignore` is the job of `blastree-git`.
2. `rayon` parallelism in `blastree-graph` and `blastree-engine` sits behind a `parallel` feature. The workspace dependencies list these crates without default features; the CLI turns `parallel` on and the WASM build leaves it off.
3. The dependency direction has no cycles: `ast ← diff ← graph ← report ← engine ← cli, wasm` and `git ← cli`.
4. Each crate defines its own options struct (`DiffOptions`, `GraphOptions`, `ReportOptions`); `.blastree.toml` is read only in `blastree-cli` and mapped onto these structs.
5. The determinism rules of §11.1 bind every crate.

---

## 5. Data Models and Trait Contracts

### 5.1. Normalized AST Intermediate Representation (`blastree-ast`)

Tree-sitter trees are tied to the source text and to their own memory layout, and comparison needs extra metadata. An arena-based IR (with index references) is therefore used.

```rust
pub type NodeId = u32;
pub type Hash32 = [u8; 32];

/// 1-based lines, 0-based byte columns. Reports use line + column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    pub start_byte: u32,
    pub end_byte: u32,
    pub start_line: u32,
    pub start_col: u32,
    pub end_line: u32,
    pub end_col: u32,
}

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
    ControlFlow,    // if, match/switch, for, while, try/catch, ternary
    ReturnOrThrow,  // return, throw/raise, yield
    Literal,
    TypeAnnotation,
    Other,
}

#[derive(Debug, Clone)]
pub struct IrNode {
    pub parent: Option<NodeId>,
    pub children: Vec<NodeId>,          // Only the (semantic) children that enter the hash
    pub kind: &'static str,             // Canonical kind name (tree-sitter kind or alias)
    pub field: Option<&'static str>,    // Tree-sitter field name in the parent (e.g. "condition")
    pub is_named: bool,                 // Tree-sitter named node? (anonymous tokens: `+`, `async`...)
    pub role: SemanticRole,
    pub label: Option<String>,          // Leaf/atomic nodes only: the canonical token
    pub subtree_hash: Hash32,           // Blake3 Merkle hash (§6.3)
    pub height: u32,                    // Leaf = 1
    pub size: u32,                      // Nodes in the subtree, itself included
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct AstArena {
    pub file_path: String,              // Relative to the repository root, '/'-separated
    pub language: LanguageId,
    pub source: std::sync::Arc<str>,
    pub root: NodeId,
    pub nodes: Vec<IrNode>,             // Pre-order layout; NodeId = index
    pub trivia: Vec<Trivia>,            // Comments and docstrings (cosmetic channel, outside the hash)
    pub parse_errors: Vec<Span>,        // ERROR / MISSING nodes
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LanguageId { TypeScript, Tsx, JavaScript, Python, Go, Rust }

#[derive(Debug, Clone)]
pub struct Trivia { pub kind: TriviaKind, pub span: Span }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TriviaKind { Comment, Docstring }
```

Changes from the draft:
- **Labels:** only leaves carry a `label`, instead of a `normalized_text: String` on every node. Storing text on inner nodes would take O(n²) memory.
- **Added fields:** `field`, `size` and a `Span` with columns.
- **No `Whitespace` role:** tree-sitter produces no whitespace nodes, so the role is gone.
- **Trivia:** comments and docstrings move to the `trivia` channel.
- **Names:** `kind` and `field` are `&'static str`. Tree-sitter 0.27 ties these names to the tree's lifetime, so each grammar's kind and field name table is copied to `'static` once per process. It is a few hundred short strings, so the memory is bounded and fixed.

The entry point is `parse_source(file_path, language, source, &ParseOptions) -> Result<ParsedFile, ParseError>`. `ParsedFile` carries the arena together with the definitions, references and entry point hints. `ParseOptions` has two limits:
- `max_nodes`: 50,000 by default; above it, `ParseError::NodeLimit`.
- `max_depth`: 1,500 nested nodes by default; above it, `ParseError::TooDeep`. It keeps the tree algorithms of later phases from overflowing the stack on deeply nested (mostly generated) files.

Either error falls back to a line-based summary of the file, with reason `node_limit` (§6.1).

### 5.2. Symbols and References

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SymbolDef {
    pub qualified_name: String,       // "PriceCalc.apply", "outer.inner", "<module>"
    pub name: String,                 // Last segment: "apply"
    pub role: SemanticRole,
    pub node: NodeId,
    pub is_exported: bool,
    pub export_names: Vec<String>,    // Names it is exported as: "default", "b" (export { a as b })
    pub signature: Option<Signature>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "type", content = "name")]
pub enum ImportedName {
    Named(String),   // import { a } / from m import a
    Default,         // import a from "m" / import { default as a } / export { default as a } from "m"
    Namespace,       // import * as ns / import pkg.mod as m / require("m") / from m import *
    SideEffect,      // import "./polyfill"
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "type")]
pub enum ReferenceKind {
    Import { module: String, imported: ImportedName, local: String },
    ReExport { module: String, imported: ImportedName, exported: String },
    Call { qualifier: Option<String> },   // Some("service") for `service.process()`
    New { qualifier: Option<String> },    // `new Foo()`
    JsxElement { qualifier: Option<String> }, // `<PriceTag />`; Some("Ui") for `<Ui.Button />`
    Decorator { qualifier: Option<String> },  // `@cache`; Some("app") for `@app.get("/x")`
    ValueRef,                             // A name passed as a value: `app.get("/x", handler)`
    Extends,                              // `class A extends B` / `class A(B)`
    TypeRef { qualifier: Option<String> }, // a type name in a type position (TS, Python annotations, Go): `x: Order`; Some("ns") for `ns.Order`
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SymbolReference {
    pub from_symbol: String,   // Qualified name of the symbol holding the reference; "<module>" at module level
    pub target: String,        // Last segment of the target name, as written
    pub kind: ReferenceKind,
    pub span: Span,
}
```

For import references, `target` is the imported name: `default`, `*` for a namespace, an empty string for a side-effect import. Unqualified JSX tags that start with a lowercase letter (`<div>`) are built-in HTML elements and produce no reference. In Python, a decorator's own call (`@app.get("/x")`) is reported only as a `Decorator`, not also as a `Call`.

### 5.3. Signature Model

```rust
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Signature {
    pub params: Vec<Param>,
    pub return_type: Option<String>,   // Type text, for messages (TS / Python annotation)
    pub return_type_hash: Option<Hash32>, // Subtree hash of the type; compared instead of the text
    pub is_async: bool,
    pub is_generator: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Param {
    pub name: String,
    pub kind: ParamKind,
    pub optional: bool,                // `?` or a default value
    pub type_text: Option<String>,
    pub type_hash: Option<Hash32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParamKind {
    Positional,       // TS/JS parameters; in Python, passable by position or keyword
    PositionalOnly,   // Python: before `/`
    KeywordOnly,      // Python: after `*` or `*args`
    Rest,             // TS `...args`, Python `*args`
    KeywordRest,      // Python `**kwargs`
}
```

The canonical type text is the annotation's source text with the formatting removed: all whitespace is deleted, except a single space between two word characters (`Array< string >` → `Array<string>`, `keyof  T` → `keyof T`). A TS overload set (`function f(a: string): string;` plus the implementation with a body) yields a single symbol with the implementation's signature. In Python, a `yield` inside a nested function does not make the outer function a generator.

### 5.4. Language Adapter (`LanguageAdapter`)

Adding a language does not change the core engine; only this trait is implemented. Methods that touch tree-sitter nodes are called only while the IR is built; the rest work on the IR (for testability and for WASM).

```rust
pub enum NodeTreatment {
    Keep,      // Normal node
    Drop,      // Meaningless delimiter token: `,` `;` `(` `)` `{` `}` `[` `]` ...
    Unwrap,    // Replaced by its single child: redundant grouping parentheses
    UnwrapField(&'static str), // Replaced by its child in this field, the rest dropped: `[]T{T{}}` -> `[]T{{}}`
    Atomic,    // Subtree reduced to one leaf: string, number, regex
    Trivia,    // Cosmetic channel outside the hash: comment, docstring
}

pub struct AtomicLeaf { pub kind: &'static str, pub label: String }

/// Synthetic wrappers that bring two equivalent spellings to the same tree (e.g. `x => x`).
pub struct SyntheticWrap {
    pub layers: &'static [(&'static str, Option<&'static str>)], // Outermost first: (kind, field name)
    pub inner_field: Option<&'static str>,                     // Field name of the wrapped node
}

/// Children whose order does not matter for the hash.
pub enum Unordered { No, All, Field(&'static str) }

pub trait LanguageAdapter: Send + Sync {
    fn language(&self) -> LanguageId;
    fn tree_sitter_language(&self) -> tree_sitter::Language;

    // --- While building the IR (on tree-sitter nodes) ---
    fn treatment(&self, node: &tree_sitter::Node, source: &[u8]) -> NodeTreatment;
    /// Canonical kind name for the hash (e.g. Python `expression_list` -> `tuple`). `kind` is the node's own kind.
    fn canonical_kind(&self, kind: &'static str) -> &'static str { kind }
    /// Canonical kind and label of an atomic node (quotes, escape sequences, number base...).
    fn atomic_leaf(&self, node: &tree_sitter::Node, kind: &'static str, raw: &str, source: &[u8]) -> AtomicLeaf;
    /// Canonical label of an ordinary leaf token (e.g. Python string prefix).
    fn leaf_label(&self, node: &tree_sitter::Node, raw: &str) -> String { raw.to_string() }
    fn synthetic_wrap(&self, node: &tree_sitter::Node, field: Option<&str>) -> Option<SyntheticWrap> { None }
    fn unordered_children(&self, kind: &str) -> Unordered { Unordered::No }
    fn classify_role(&self, node: &tree_sitter::Node) -> SemanticRole;

    // --- On the IR ---
    fn extract_definitions(&self, arena: &AstArena) -> Vec<SymbolDef>;
    /// `defs` is needed to find each reference's `from_symbol` (the innermost definition holding it).
    fn extract_references(&self, arena: &AstArena, defs: &[SymbolDef]) -> Vec<SymbolReference>;
    fn entry_point_hints(&self, arena: &AstArena, defs: &[SymbolDef]) -> Vec<EntryPointHint>;
}
```

`is_exported`, the signature and the docstring are detected in `extract_definitions`, because they need the file's context (e.g. Python `__all__`, TS `export { a as b }` lists). The language is chosen from the extension in the file policy (`language_for_path`, §6.1), not in the adapter, so TS and TSX share one adapter type.

Entry point hints come from language-specific patterns, so `EntryPointKind` and `EntryPointHint` are defined in `blastree-ast`; `blastree-graph` uses them (§5.6, §7.6):

```rust
pub struct EntryPointHint {
    pub kind: EntryPointKind,
    pub symbol: String,     // Qualified name in this file, or a local name bound by an import
    pub line: u32,
    pub evidence: String,   // E.g. "@app.get", "app.get('/users')"
}
```

### 5.5. Diff Models (`blastree-diff`)

```rust
/// Ordered from low to high; a change's category is the maximum over its rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeCategory {
    Cosmetic,      // Comment, formatting, equivalent spelling, import order, docstring
    Structural,    // Move, local rename, type annotation only (not exported)
    Behavioral,    // Condition, loop, call, literal, return/error flow, new code
    BreakingApi,   // A change that breaks the public API (§6.7, §6.8)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EditAction {
    Inserted,
    Deleted,
    Updated,
    Renamed,
    Moved,
    MovedAndUpdated,
    CrossFileMoved,
    CrossFileMovedAndUpdated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceKind {
    ConditionChanged,
    OperatorChanged,          // Operator or keyword token: `>` -> `>=`, `let` -> `const`
    CallChanged,
    LiteralChanged,
    ReturnOrThrowChanged,
    ExpressionChanged,        // Any other changed expression
    StatementInserted,
    StatementDeleted,
    StatementMoved,           // Reordered, or moved to another block
    SignatureChanged,
    ExportRemoved,
    ExportChanged,            // Export list / re-export changed; no export removed
    ImportChanged,            // Import added, removed, changed or reordered
    LocalRename,
    TypeAnnotationChanged,
    DanglingReference,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Evidence {
    pub kind: EvidenceKind,
    pub category: ChangeCategory,     // The category this evidence contributes to the change
    pub old_line: Option<u32>,
    pub new_line: Option<u32>,
    pub detail: String,               // E.g. "`>` -> `>=`"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LineRange { pub start: u32, pub end: u32 }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SemanticChange {
    pub id: String,                        // Stable fingerprint (§6.6)
    pub file_path: String,                 // Head path (base path if deleted)
    pub old_file_path: Option<String>,     // File rename or CrossFileMoved source
    pub symbol: Option<String>,            // Qualified name in head
    pub old_symbol: Option<String>,        // Qualified name in base, for Renamed / when different
    pub role: SemanticRole,
    pub action: EditAction,
    pub category: ChangeCategory,
    pub is_exported: bool,
    pub old_span: Option<LineRange>,
    pub new_span: Option<LineRange>,
    pub evidence: Vec<Evidence>,           // At most 20 entries; the rest count in `evidence_truncated`
    pub evidence_truncated: u32,
    pub summary: String,
}

/// One file of the pull request: its base and head versions. A git rename is one
/// pair; an added file has no `old`, a deleted file no `new`.
pub struct FilePair<'a> { pub old: Option<&'a ParsedFile>, pub new: Option<&'a ParsedFile> }

pub struct LineStats { pub semantic: u32, pub structural: u32, pub cosmetic: u32 } // total(), noise_ratio_percent()
pub struct FileLineStats { pub file_path: String, pub old_file_path: Option<String>, pub lines: LineStats }

pub struct DiffResult {
    pub changes: Vec<SemanticChange>,   // Ordered by (path, line, symbol, id)
    pub files: Vec<FileLineStats>,      // In input order
    pub lines: LineStats,               // Totals
}

/// Thresholds are integer percentages (deterministic comparison).
pub struct DiffOptions {
    pub min_height: u32,                // 2
    pub dice_min_percent: u32,          // 50
    pub rename_dice_min_percent: u32,   // 75
    pub bag_same_name_min_percent: u32, // 30
    pub bag_min_percent: u32,           // 75
    pub max_evidence: usize,            // 20
}

pub fn diff_files(pairs: &[FilePair<'_>], options: &DiffOptions) -> DiffResult;
```

In Phase 2, `blastree-diff` sees only the pull request's files. Two decisions that need project-wide knowledge are raised in Phase 3 by `blastree-graph`:
- An exported symbol moved to another file: `BreakingApi` if something still imports it from the old path.
- A deleted symbol referenced from other files: a dangling reference.

`blastree-diff` reports both as `Structural` for the time being. It finds dangling references within the same file itself.

### 5.6. Graph and Blast Radius Models (`blastree-graph`)

```rust
/// Ordered from low to high: `Heuristic < SameModule < Exact`.
/// A chain's confidence is the `min()` of its edges (the weakest link).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeConfidence {
    Heuristic,     // Call through an object of unknown type, match with several candidates
    SameModule,    // Target resolved through an indirection (barrel re-export, inheritance, alias fallback)
    Exact,         // Definition in the same file, or an explicit import resolved directly
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SymbolKey { pub file_path: String, pub qualified_name: String }

/// Defined in `blastree-ast` (§5.4), used here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryPointKind { HttpRoute, Main, ScheduledJob, PublicPackageExport, Configured }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlastRadiusItem {
    pub symbol: SymbolKey,
    pub line: u32,                          // Definition line of the affected symbol
    pub hop_distance: u32,                  // Calls away from the changed symbol (>= 1)
    pub confidence: EdgeConfidence,         // Lowest edge confidence along the chain
    pub entry_point: Option<EntryPointKind>,
    pub is_test_file: bool,
    pub call_chain: Vec<String>,            // E.g. ["checkoutHandler", "applyPromo", "calculateTax"]
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlastRadius {
    pub change_id: String,
    pub changed_symbol: SymbolKey,
    pub entry_point: Option<EntryPointKind>, // When the changed symbol is itself an entry point
    pub definite: Vec<BlastRadiusItem>,     // Exact / SameModule
    pub possible: Vec<BlastRadiusItem>,     // Heuristic
    pub dangling_references: Vec<Location>, // §7.4
}

/// `line` and `col` are 1-based (as in SARIF).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Location { pub file_path: String, pub line: u32, pub col: u32 }

/// One term of the risk score (§7.7). `points` is negative for the test coverage discount and the cap at 100.
pub struct RiskTerm { pub kind: RiskTermKind, pub count: u32, pub points: i32 }
pub enum RiskTermKind {
    BreakingChange, BehavioralChange, DirectCaller, IndirectCaller,
    PossibleDirectCaller, PossibleIndirectCaller, EntryPoint, TestCoverage, Cap,
}
```

**Input and output.** `blastree-graph` never touches the file system; it takes everything in memory:

```rust
pub struct GraphInput<'a> {
    pub head: &'a [&'a ParsedFile],      // Every supported source file in the head tree
    pub base: &'a [&'a ParsedFile],      // Base versions of the files the pull request changed or deleted
    pub project_files: &'a BTreeMap<String, String>, // package.json, pnpm-workspace.yaml, tsconfig.json, jsconfig.json, go.mod (head)
}

pub struct GraphOptions {
    pub max_depth: u32,                  // 5
    pub heuristic_candidate_limit: usize,// 5
    pub stoplist_extra: Vec<String>,
    pub test_patterns: Option<Vec<String>>,   // None: the defaults of §7.6
    pub entry_points: EntryPointConfig,       // files / decorators / call_patterns
    pub tsconfig: Option<String>,             // None: the nearest tsconfig.json (else jsconfig.json) above each file
    pub python_source_roots: Option<Vec<String>>, // None: the root + src (if present)
}

pub struct GraphResult {
    pub changes: Vec<SemanticChange>,    // With the §7.4 upgrades applied, re-sorted, new ids
    pub blast_radius: Vec<BlastRadius>,  // One entry per seed, in change order
    pub dangling: Vec<DanglingGroup>,    // Every base-only symbol head still refers to
    pub risk: RiskAssessment,
    pub unresolved_dynamic_calls: u32,
    pub unresolved_imports: u32,         // Relative imports that resolve to no file
    pub warnings: Vec<String>,
}

pub fn build_graph(input: &GraphInput, options: &GraphOptions) -> Result<CallGraph, GraphError>;
pub fn analyze(input: &GraphInput, diff: &DiffResult, options: &GraphOptions) -> Result<GraphResult, GraphError>;
pub fn risk_score(inputs: &RiskInputs) -> RiskAssessment; // §7.7, a pure function
```

The category is part of the id (§6.6), so changes whose category was raised get their ids recomputed with `blastree_diff::finalize_changes`. `GraphError` is returned only for an invalid test or entry point glob.

### 5.7. Top-Level Report Model (JSON schema v1)

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalysisReport {
    pub schema_version: u32,              // = 1
    pub tool_version: String,
    pub base: RevisionInfo,               // { requested: "main", sha: "<merge-base sha>" }
    pub head: RevisionInfo,               // { requested: "HEAD", sha: "..." } or the working tree
    pub stats: Stats,
    pub changes: Vec<SemanticChange>,     // Ordered by (file_path, line, symbol, id)
    pub blast_radius: Vec<BlastRadius>,   // One entry per Behavioral/BreakingApi change
    pub dangling: Vec<DanglingGroup>,     // Symbols only in base that head still uses (§7.4)
    pub risk: RiskAssessment,
    pub non_ast_files: Vec<NonAstFile>,   // Unsupported / excluded / fallback files, sorted by path
    pub warnings: Vec<Warning>,           // Parse errors, unreadable tsconfig...; sorted by (file, message)
}

pub struct RevisionInfo {
    pub requested: String,                // The name the user gave; "WORKING_TREE" for the working tree
    pub sha: Option<String>,              // base: the merge-base SHA; null for head in the working tree
}

pub struct Warning {
    pub file_path: Option<String>,        // null for warnings not tied to a file
    pub message: String,
}

pub struct Stats {
    pub files_changed: u32,
    pub files_analyzed: u32,
    pub lines_added: u32,
    pub lines_deleted: u32,
    pub lines_cosmetic: u32,
    pub lines_structural: u32,
    pub lines_semantic: u32,
    pub noise_ratio_percent: u8,          // (cosmetic + structural) / total, rounded down
    pub changes_by_category: CategoryCounts, // { breaking_api, behavioral, structural, cosmetic }
    pub unresolved_dynamic_calls: u32,
    pub unresolved_imports: u32,          // Relative imports that resolve to no file
}

pub struct RiskAssessment {
    pub score: u8,                        // 0–100
    pub band: RiskBand,                   // low | medium | high
    pub breakdown: Vec<RiskTerm>,         // An explanation of each scoring term
}

pub struct NonAstFile {
    pub path: String,                     // Head path (base path for a deleted file)
    pub old_path: Option<String>,         // Base path of a rename
    pub reason: NonAstReason,             // unsupported_language | excluded | too_large | binary
                                          // | non_utf8 | node_limit | parse_errors
    pub lines_added: u32,
    pub lines_deleted: u32,
}
```

Statistics:
- `files_changed` is git's count of changed files (a rename is one file); `files_analyzed` is how many of them were analyzed on the AST.
- `lines_added` and `lines_deleted` are counted for each changed file with a `similar` (Myers) line diff; they are 0 for binary files.
- `lines_cosmetic`, `lines_structural` and `lines_semantic` cover only the files analyzed on the AST (§6.9).

In JSON, enum values are written in `snake_case` (e.g. `"category": "breaking_api"`). Every backward-incompatible change to the schema increments `schema_version`.

---

## 6. Core Algorithms

### 6.1. File Policy and Preprocessing

For each changed file, in order:

1. **Exclusion (by path):** the default list plus `analysis.exclude`:
   - Lock files: `package-lock.json`, `yarn.lock`, `pnpm-lock.yaml`, `Cargo.lock`, `poetry.lock`, `Pipfile.lock`, `uv.lock`, `go.sum`
   - Generated or minified: `*.min.js`, `*.min.css`, `*.map`, `*.pb.go`, `*_pb2.py`, `*_pb2_grpc.py`
   - Directories: `node_modules/`, `dist/`, `build/`, `vendor/`, `.venv/`, `__generated__/`
   - Paths marked `linguist-generated` or `linguist-vendored` in `.gitattributes`
2. **Size:** `> analysis.max_file_bytes` (1 MiB by default) → `too_large`.
3. **Binary:** a NUL byte in the first 8000 bytes → `binary` (the same rule as git).
4. **Generated content:** an `@generated` marker in the first 5 lines, or Go's `// Code generated ... DO NOT EDIT.` line before the package clause (looked for in the first 200 lines, since license headers come first) → `excluded`.
5. **Encoding:** a leading UTF-8 BOM is dropped; invalid UTF-8 → `non_utf8`.
6. **Language (by extension):**

| Extension | Grammar |
| :--- | :--- |
| `.ts`, `.mts`, `.cts`, `.d.ts` | `tree-sitter-typescript` → `LANGUAGE_TYPESCRIPT` |
| `.tsx` | `tree-sitter-typescript` → `LANGUAGE_TSX` |
| `.js`, `.jsx`, `.mjs`, `.cjs` | `tree-sitter-javascript` |
| `.py`, `.pyi` | `tree-sitter-python` |
| `.go` | `tree-sitter-go` |
| `.rs` | `tree-sitter-rust` |

Anything else → `unsupported_language`. Files turned away by these steps are not silently skipped; the report lists them, with line statistics, in its "not analyzed on the AST" section.

7. **Parse errors:** tree-sitter is error-tolerant and produces `ERROR`/`MISSING` nodes. If error nodes exceed 5% of the IR nodes, the file falls back to a line-based summary with reason `parse_errors`. Otherwise the analysis continues and a warning tied to the file is added (for the head side only).
8. **Node limit:** files whose IR exceeds `analysis.max_nodes` nodes (50,000 by default) or nests deeper than 1,500 levels fall back to a line-based summary (`node_limit`). They cannot be parsed, so they do not enter the call graph either; edges into them are missing.
9. **Both sides together:** if either side of a changed file is turned away by one of the steps above, the whole file is outside the AST analysis (the reason is taken from the head side first). The side that was not turned away and was parsed still enters the call graph. Unchanged head files go through the same policy; those turned away silently stay out of the graph.

> **There is no time limit.** Time-based cut-offs produce different output on different machines and break determinism; only byte and node count limits are used.

### 6.2. IR Construction and Canonicalization of Equivalent Spellings

The IR is built by a pre-order walk over the tree-sitter tree. `LanguageAdapter::treatment` is applied to every node:

**a) `Trivia` — the cosmetic channel outside the hash**
- All comments.
- Python docstrings: the **first** statement in the body of a module, class or function, when it is a lone string literal (`expression_statement > string`). In Python a docstring is a string expression, not a comment; without this rule a docstring change would wrongly count as `Behavioral`.

**b) `Drop` — meaningless delimiters**
- Anonymous delimiter tokens: `,` `;` `(` `)` `[` `]` `{` `}` and their equivalents in each language. The structure is already carried by the parent node's kind (`arguments`, `array`, `object`, `tuple`...), so dropping these tokens is safe. Trailing commas and semicolon/ASI differences disappear as a result.
- **Exception (Rust):** the arguments of a macro call or attribute (`vec![...]`, `#[derive(...)]`) are a token tree, raw tokens whose delimiters are the only structure. They are kept there, so `vec![(1, 2)]` and `vec![[1, 2]]` stay different; only a trailing comma before the closing delimiter is dropped.
- **Operators and keywords are kept** (`+`, `===`, `!`, `?.`, `async`, `static`, `await`...): they carry meaning.

**c) `Unwrap` — redundant grouping parentheses**
- `parenthesized_expression` (and Go's `parenthesized_type`) is always replaced by its single child. **No precedence analysis is needed**, because the shape of the tree already encodes precedence: `(a + b) * c` and `a + b * c` produce different shapes, while `(a * b) + c` and `a * b + c` produce the same one.
- **Exception (TS/JS):** the parentheses are kept when the inner expression contains an optional chain (`?.`) and the parentheses are the object of a member access or call. `(a?.b).c` and `a?.b.c` differ semantically (the short-circuit scope).

**d) `Atomic` — literals reduced to a single leaf**

In tree-sitter, string literals are not leaves (they have `string_fragment`, `escape_sequence`, `string_start`... children). Canonicalization therefore works on the whole literal node, not on leaf tokens:

| Literal | Canonical form |
| :--- | :--- |
| TS/JS string (`'..'`, `".."`) | Escape sequences (`\'`, `\"`, `\n`, `\xHH`, `\uHHHH`, `\u{H..}`, line continuation) are decoded and re-encoded in one canonical form. Raw text on an invalid escape. |
| TS/JS template literal | Not normalized in v1 (stays structural). |
| TS/JS number | Every JS number is an IEEE-754 `f64`, so `0x/0o/0b`, `_` separators and exponents are decoded, the value converted to `f64` and written with Rust's shortest round-trip form (`0xFF`, `255`, `2.55e2` → `255`). Legacy octal (`017`) stays raw. BigInt (`10n`) is kept apart: its digits are normalized and the `n` kept. |
| Python string | The prefix is parsed (case-insensitive: `r`, `b`, `u`, `f`, `rb`, `br`...). `u` is meaningless and dropped; **`b` is kept** (`b'x'` is bytes, `'x'` is str). Single vs triple quotes are ignored; without `r`, escapes are decoded and the label comes from the decoded value (`r'\n'` = `'\\n'`). An f-string without interpolation is atomic like a plain string (`f'x'` = `'x'`); an f-string with interpolation is not atomic, only its quote tokens are canonicalized (`f'{a}'` = `f"{a}"`). |
| Python number | **The type is kept:** integers (`0x`, `0o`, `0b`, `_`, letter case) are converted to decimal and labelled with an `int:` prefix (raw lowercase text without `_` on overflow); floats with the shortest `f64` form and a `float:` prefix; imaginary numbers with a `complex:` prefix. So `1` ≠ `1.0` stays true, while `1_000` = `1000` and `0xFF` = `255`. |
| Go string (`".."`, `` `..` ``) | Go strings are byte sequences: escapes (`\n`, `\"`, `\xHH`, `\ooo`, `\uHHHH`, `\UHHHHHHHH`) are decoded to bytes, so `"\xc3\xa9"`, `"é"` and `"é"` are one string. Raw strings lose their carriage returns (Go spec), so `` `a"b` `` = `"a\"b"`. Raw text when the bytes are not valid UTF-8 or an escape is invalid. |
| Go rune (`'a'`) | Labelled with its code point and a `rune:` prefix: `'a'` = `'\x61'` = `'a'`, but not `97` (a different default type). |
| Go number | Go constants are exact, so floats are **not** rounded to `f64`: the label is the exact decimal value, as significant digits and a power of ten (`1.5e3` = `1500.0` → `float:15e2`; `0.1` ≠ `0.10000000000000000001`). Integers are converted to decimal with an `int:` prefix (`0x1F`, `0o37`, `037` → `int:31`: a leading `0` means octal). Imaginary numbers get an `imag:` prefix (`1i` = `1.0i`). Hexadecimal floats stay raw. |
| Rust string (`".."`, `r#".."#`, `b".."`, `c".."`) | Escapes (`\n`, `\xHH`, `\u{H..}`, line continuation) are decoded and the label is the decoded value, so a raw string equals its escaped spelling (`r"a"` = `"a"`). **`b` and `c` prefixes are kept** (`&[u8]` and `&CStr` are different types); `br".."` = `b".."`. Byte strings that are not UTF-8 are labelled with their bytes. |
| Rust char and byte (`'a'`, `b'a'`) | The code point with a `char:` or `byte:` prefix: `'A'` = `'\x41'` = `'\u{41}'`, but `b'A'` (a `u8`) is not `'A'`. |
| Rust number | Like Go, values are exact: integers become decimal (`0x1F`, `0o37`, `3_1` → `int:31`), floats their exact decimal (`1.5e3` = `1500.0`, `1.` = `1.0`). **The type suffix is kept** (`1u8` → `int:1:u8`, so `1` ≠ `1u8`); `f32`/`f64` on a decimal integer makes a float (`2f32` = `2.0_f32`). |
| Rust visibility (`pub`, `pub(crate)`) | One leaf labelled with its compact text (`pub( crate )` = `pub(crate)`), so that narrowing a visibility is an update of one node and the many `pub` tokens of a file are not matched across items. |
| Regex | Raw text. |

**e) Structural equivalences (synthetic normalization)**

| Case | Rule |
| :--- | :--- |
| TS/JS arrow function with one parameter: `x => x` vs `(x) => x` | The unparenthesized parameter is hashed inside a synthetic `formal_parameters` wrapper that matches the grammar. |
| TS/JS quoted object key: `{'a': 1}` vs `{a: 1}` | A string key whose value is a valid identifier is labelled as a `property_identifier`. |
| Python `return 1, 2` vs `return (1, 2)` | `expression_list` is hashed under the alias `tuple` (`canonical_kind`). |
| Python `a, b = c` vs `(a, b) = c` | `pattern_list` is hashed under the alias `tuple_pattern`. |
| Order of named import/export lists: `import { b, a }`, `export { b, a }`, `from m import b, a`, `import os, sys` | Specifier children are sorted by hash (treated as an unordered set). |
| JSX text: `<div>\n  hello\n</div>` vs `<div>hello</div>` | React's JSX whitespace rule applies: lines are trimmed at line breaks, whitespace-only lines are dropped, the rest are joined with single spaces; whitespace within a line is kept. A JSX text node left empty is dropped. |
| JSX space kept at a line break: `<b>a</b> <i>b</i>` vs `<b>a</b>{" "}` + line break + `<i>b</i>` | A JSX expression holding only a string literal counts as text. Adjacent text children (each cleaned by the rule above) are joined and hashed as one `jsx_text` leaf. |
| TS/JS `new Foo` vs `new Foo()` | An empty argument list of `new` is dropped. |
| TS/JS stray `;` between statements: `a();;` vs `a();` | An `empty_statement` in a statement list is dropped (but not as the body of `if`, `for`...). |
| TS leading `\|` or `&`: `type T = \| A \| B` vs `type T = A \| B` | A union or intersection type with a single member is replaced by that member. |
| Python `class A():` vs `class A:` | An empty base class list is dropped. |
| Go `import "a"` vs `import ("a")`; `var x int` vs `var (x int)` | A bare import or variable spec is hashed inside a synthetic `import_spec_list` / `var_spec_list`, like the grouped form. (`const` and `type` groups already have the same shape.) |
| Go import order: `import ("os"; "fmt")` vs `import ("fmt"; "os")` | The specs of an import list are an unordered set (gofmt sorts them anyway). |
| Go `for ;; {}` vs `for {}`; a stray `;` | An empty `for_clause` and an `empty_statement` are dropped. |
| Go `func f() (int)` vs `func f() int` | A result list holding a single unnamed type is replaced by that type (`Unwrap`). A named result, `(n int)`, is kept. |
| `gofmt -s`: `[]T{T{1}}` vs `[]T{{1}}`; `[]*T{&T{1}}` vs `[]*T{{1}}`; `map[K]V{K{1}: V{2}}` vs `map[K]V{{1}: {2}}` | `UnwrapField("body")`: a composite literal written as an element, key or value of an array, slice or map literal is replaced by its `{...}` body when its type is written the same way (whitespace ignored) as the element, key or value type. The outer literal's type is read from its own text, or, when it is itself elided, from the literal around it. For `&T{...}` the expected type must be `*T`, and the `&` goes too (`UnwrapField("operand")`). Like gofmt, the rule only reads the syntax: `S{T{}}` with a struct type `S`, or `[]any{T{}}`, keeps its `T`. |
| `gofmt -s`: `s[a:len(s)]` vs `s[a:]` | The end of a slice expression is dropped when it is `len(s)`, `s` is the sliced identifier itself and there is no capacity. `s.f[a:len(s.f)]` is kept, as gofmt keeps it. |
| `gofmt -s`: `for x, _ = range v` vs `for x = range v`; `for _ = range v` vs `for range v` | A blank second variable of a `range` clause is dropped; an all-blank left side is dropped with its `=` or `:=`. |
| Rust attributes: `#[derive(Debug)] struct A;` vs the same on two lines | Attributes are siblings of the item they annotate in the grammar. The IR builder wraps a run of attributes (and the comments among them) and the next item in a synthetic `attributed_item` node, like a Python `decorated_definition`, so an attribute change is a change of the definition (`LanguageAdapter::is_attribute`). |
| Rust `use a::{c, b}` vs `use a::{b, c}` | The names of a `use` list are an unordered set (rustfmt sorts them). |
| Rust `return x;` vs `return x` at the end of a block (also `break`, `continue`) | rustfmt adds the `;`; the expression diverges either way, so the statement is replaced by the expression. `x;` and `x` stay different. |
| Rust stray `;`: `match x { .. };` | An `empty_statement` is dropped. Parentheses are unwrapped, except around a called field: `(self.f)()` calls a field, `self.f()` a method. |

> **Limit:** these rules cover the common transformations of Prettier, Black and gofmt (with and without `-s`); a bit-identical hash for every formatter's output is not guaranteed. Coverage is measured with a test corpus of real Prettier, Black and gofmt output (§12). rustfmt is covered by the equivalence tests so far; a rustfmt corpus is planned with the Rust call graph (Phase 11b).

### 6.3. Merkle Hash

`subtree_hash` is computed bottom-up (from the leaves to the root) with `blake3`. To avoid ambiguity, fields are **length-prefixed** and the node type is **tagged**:

```text
leaf:       H = blake3( 0x00 || u32_le(len(kind)) || kind || u32_le(len(label)) || label )
inner node: H = blake3( 0x01 || u32_le(len(kind)) || kind || u32_le(n) || H(child_0) || ... || H(child_{n-1}) )
```

- `kind` is the **text** of `canonical_kind`, not the numeric `kind_id`: grammars of the same family (TS, TSX, JS) have different `kind_id`s, and moves from `.ts` to `.tsx` must still match.
- `Trivia` and `Drop` nodes do not enter the hash; an `Unwrap` node is replaced by its child, an `UnwrapField` node by its child in that field; an `Atomic` node enters as a leaf with its canonical label.
- Symbol names (identifiers) are part of the hash; a rename changes the hash and is caught by bottom-up matching (§6.4).

**Result:** the subtree hash stays the same when a function moves 200 lines down, is split from one line into five, or changes its comments, quote style or trailing commas.

### 6.4. Tree Matching (4 phases)

Matching is an adaptation of the GumTree algorithm. File pairs are formed as follows: a changed file → (base, head); a git rename → (old path, new path) as **one file pair**; an added file → (empty, head); a deleted file → (base, empty).

**Phase A — top-down within a file (isomorphic subtrees):**
- The nodes of both trees go into priority queues by `height`. Starting from the highest, subtrees with equal `subtree_hash` and `height >= min_height` (2 by default) are matched, together with all their descendants.
- When the same hash has several candidates, the candidate pairs are held back and finally chosen by the Dice similarity of their parents, with the smallest pre-order index difference breaking ties (deterministic). Only pairs that pass the definition scope constraint of phase B are kept, so a small repeated subtree of one definition (a Rust `pub(crate)`, a common call) is not matched into another definition.

**Phase B — one-to-one moves across the pull request (`CrossFileMoved`):**
- The **maximal** definition subtrees still unmatched after phase A (`FunctionDef`, `MethodDef`, `ClassOrStructDef`, `InterfaceOrTraitDef`, `TypeAliasDef`; excluding those whose ancestor is also in the pool) are collected into two pools: `GlobalDeleted` and `GlobalInserted`.
- Pairs in different files with exactly equal `subtree_hash` are matched 1:1. With several candidates for the same hash, the same name wins first, then the order of (path, line).
- This phase runs **before** bottom-up matching, so a function moved to another file is not wrongly matched with an unrelated function of similar shape in its old file.

**Phase C — bottom-up plus recovery within a file:**
- The old tree is walked in post-order. For every unmatched `u` with at least one matched descendant, the candidates `v` are the unmatched nodes in the new tree **with the same `canonical_kind`**. Score:

$$\text{Dice}(u, v) = \frac{2 \cdot |\{(x, y) \in M : x \in \text{desc}(u),\ y \in \text{desc}(v)\}|}{|\text{desc}(u)| + |\text{desc}(v)|}$$

- The highest-scoring candidate with `Dice >= 0.5` is matched. **Extra constraint for definition nodes:** when the symbol names differ the threshold is `0.75` (rename detection; below it they count as two separate functions). The roots are always matched.
- **Definition scope constraint for other nodes:** a node that is not a definition matches only a candidate whose innermost enclosing definition can be the partner of its own. If either enclosing definition is already matched, the two must be matched to each other. If both are unmatched, they need the same qualified name, or neither name may exist on the other side (a rename). Without this, when a function is deleted while another one gains a parameter of the same type, the deleted function's parameter `x: number` would match the new `retries: number`, and both changes would list "`x` -> `retries`".
- **Members identified by name:** a Go struct field or interface method matches only a member with the same name (an embedded field is named after its type), in this phase and in recovery. Without this, removing `Retries` from `struct { Timeout; Retries; Name; debug }` would pair the remaining fields by position (`Retries` → `Name`, `Name` → `debug`...) instead of reporting one deleted field.
- **Recovery:** for every matched pair `(u, v)`, the unmatched children are matched with a longest common subsequence (LCS) in three passes, in order: (1) the same `subtree_hash`, (2) the same `canonical_kind` and the same `label`, (3) the same `canonical_kind`. Without this step leaf changes such as `>` → `>=` or `foo` → `bar` would show up as a deletion plus an insertion instead of `Updated`.
  - The "same kind" rule of (3) is widened for anonymous tokens: two anonymous leaves in the same field (`operator`, `kind`...) count as compatible. `>` and `>=` are different kinds in tree-sitter; without this rule an operator change could not be `Updated`.
  - In (2) and (3), a definition node matches only a definition with the same name. Renames are detected only by the Dice threshold (`0.75`); otherwise two small functions, one added in place of the other, would wrongly become `Renamed`. Definition wrappers (§6.6) carry the names of the definitions they wrap: the `export function slugify` wrapper does not match the re-export `export { slugify } from "./strings"` or another function's `export`.
  - Recovery is applied recursively to the pairs matched by (2) and (3).

**Phase D — similarity-based moves across the pull request (`CrossFileMovedAndUpdated`):**
- For the definitions left in the pools after phase C, Dice **cannot be used**: the descendants of two subtrees in different files were never matched, so the score is always 0. A **hash bag similarity**, which needs no mapping, is used instead:

$$\text{BagSim}(u, v) = \frac{2 \cdot |B(u) \cap B(v)|}{|B(u)| + |B(v)|}$$

  Here `B(x)` is the multiset of `subtree_hash` values of the descendants of `x` with `height >= 2` (multiset intersection).
- Acceptance rules for a candidate (within the same role family):
  - (a) **The same name**, unique in both pools, with `BagSim >= 0.3`. Rule (a) does not apply when a common name such as `__init__`, `constructor`, `render` or `main` has several candidates.
  - (b) `BagSim >= 0.75`.
- Under rule (a) the score is `max(BagSim, ShapeSim)`. `ShapeSim` is the same formula over a bag of "shape hashes" that ignore identifier names (`identifier`, shorthand property names). A function moved with its local variables renamed is matched as well (the §12.2 scenario). Rule (b) uses `BagSim` only; matching two differently named functions by shape would produce false positives.
- The pools include definitions of the same file pair too: a same-named definition in the same file that bottom-up matching missed (e.g. with its body completely rewritten) is matched here and becomes `Updated`.
- Pairs are matched greedily 1:1, by score descending, ties broken by (old path, old line, new path, new line). For every accepted pair, phases A and C run between the two subtrees to obtain the inner actions.

### 6.5. Node Actions

Node-level actions are derived from the mapping `M`:

- **Deleted:** a node unmatched in the old tree. **Inserted:** a node unmatched in the new tree. Only the **root** of an unmatched region produces an action (a node whose parent is matched, that is the file root, or that is itself a definition); the 10 nodes of one inserted expression are not 10 separate actions.
- **Updated:** a matched leaf/atomic pair whose `label` (or anonymous token kind) differs.
- **Moved:** for a matched `(u, v)`, when `parent(u)` and `parent(v)` are not matched to each other, **or** when `v` is not in the longest increasing subsequence (LIS) of its matched siblings (a reorder).
  - For definition nodes, the "parent" is the first node above the wrappers (`export_statement`, `lexical_declaration`...). Removing a function's `export` therefore does not count as a move.
  - The children of a pair with equal `subtree_hash` are not checked for order: equal hashes mean the order is canonically irrelevant (e.g. import specifiers).
- **CrossFileMoved:** definition roots matched in phase B or D.

> **A line shift is not a move.** Adding a function at the top of a file changes the line numbers of every function below it, but their relative order among siblings stays the same; thanks to the LCS rule they are not reported as `Moved`.

### 6.6. Aggregation at the Symbol Level

GumTree produces hundreds of node actions for a pull request; the report is per symbol. The aggregation rules:

1. Each node action is assigned to the **innermost definition** containing it (for matched pairs, the old and new sides are the same definition pair). Actions outside every definition go to the file's `<module>` pseudo-symbol.
2. Nested definitions: an action inside a method belongs to the method; the class gets only the actions outside every method (field definitions, inheritance list, decorators).
3. One `SemanticChange` is produced for each definition pair or single definition:

| Case | `action` |
| :--- | :--- |
| Only in old | `Deleted` |
| Only in new | `Inserted` |
| Different name | `Renamed` (with inner changes, the category rises to theirs) |
| Matched to another file, equal / different hash | `CrossFileMoved` / `CrossFileMovedAndUpdated` |
| Definition node `Moved`, equal / different hash | `Moved` / `MovedAndUpdated` |
| Different hash | `Updated` |
| Equal hash but different raw text (comment, formatting, docstring) | `Updated` (category `Cosmetic`) |
| Equal hash and raw text, not moved | No change |

4. Unchanged methods of a moved class are not reported separately. Likewise, for a class added or deleted as a whole, only the outermost definition is reported, not its methods.
5. **Wrappers:** a node that only wraps definitions (`export function f`, `const f = () => {}`; at most 4 nodes besides the definitions) produces no evidence when inserted or deleted; the definition itself is reported. When a wrapper moves, the definitions inside it count as moved.
6. **The "different raw text" comparison** is made with nested definitions (and their wrappers) cut out. For `<module>`, the remaining pieces are also trimmed and their whitespace collapsed, so adding, deleting or moving a function does not produce a spurious cosmetic change in `<module>`.
7. Every node action becomes an `Evidence` record. The walk goes from the node towards the definition root, and the first matching rule wins:

| Priority | Case | Evidence | Category |
| :--- | :--- | :--- | :--- |
| 1 | Inside an import declaration | `ImportChanged` | Move: `Cosmetic` (`Structural` for a side-effect import); adding/removing a side-effect import: `Behavioral`; anything else: `Structural` |
| 2 | In an export declaration's list (not inside the definition it declares) | `ExportChanged`; a removed re-export: `ExportRemoved` | `Structural`; a removed re-export: `BreakingApi` |
| 3 | Inside a Go package clause (`package pricing`: the name importers refer to the package by; every added or deleted file has one) | `ExportChanged` | `Structural` |
| 4 | Inside a type annotation | `TypeAnnotationChanged` | `Structural` |
| 5 | In the definition's own parameter list, outside default values | `SignatureChanged` | `Structural` (an incompatibility adds a separate `BreakingApi` evidence through §6.8) |
| 6 | An updated anonymous token | `OperatorChanged` | `Behavioral` |
| 7 | In the `condition` field of a `ControlFlow` node | `ConditionChanged` | `Behavioral` |
| 8 | A literal | `LiteralChanged` | `Behavioral` |
| 9 | An inserted/deleted/moved statement (its parent is a block) | `StatementInserted` / `StatementDeleted` / `StatementMoved` | `Behavioral` |
| 10 | The nearest `return`/`throw` or call within the same statement | `ReturnOrThrowChanged` / `CallChanged` | `Behavioral` |
| 11 | Anything else | by action: `StatementInserted` / `StatementDeleted` / `ExpressionChanged` / `StatementMoved` | `Behavioral` |

   Special cases:
   - **Interfaces and types:** evidence inside interface/type definitions is `Structural` whatever the table says, since types have no runtime behavior. If the definition is exported, though, deleting or updating a member is `BreakingApi`, because it breaks its users.
   - **Names:** updating the definition's own name produces no evidence (that is the `Renamed` action).
   - **Moves across region boundaries:** a node moved into or out of an inserted or deleted region is not reported as evidence (the region's evidence covers it); it counts only for line attribution.
   - **Limits:** evidence is merged per line, and at most 20 entries are kept per change (highest categories first, then line order).
8. **Stable id:** `id = hex(blake3(category | action | old_file_path | file_path | old_symbol | symbol | ordinal))[..16]`.
   - The fields are separated by `U+001F`.
   - `ordinal` is the number of earlier changes in the sorted list that have the same fields.
   - Line numbers are not part of the id, so the same change keeps its id across later commits even when its lines shift (for SARIF `partialFingerprints` and annotation deduplication).

### 6.7. Classification Decision Matrix

A change's category is the **maximum** over all the rules that match it.

| Detected case | Category | Default pull request view |
| :--- | :--- | :--- |
| Equal hash, only the raw text differs: indentation, line breaks, comments, docstrings, quotes, trailing commas, redundant parentheses, number spelling | `Cosmetic` | Hidden (statistics only) |
| Only the order of import declarations or named import specifiers changed | `Cosmetic` | Hidden |
| A side-effect import (`import "./polyfill"`) moved relative to the other imports | `Structural` | A note in the details section |
| A definition moved within the file, equal hash | `Structural` | One line: `Moved: L12 → L98` |
| A definition moved to another file, equal hash; not exported **or** nothing imports it from the old path any more **or** the old file re-exports it | `Structural` | One line: `CrossFileMoved: utils.ts → pricing.ts` |
| Local renames only (rules below) | `Structural` | Details section |
| Only a type annotation changed in a definition that is not exported | `Structural` | Details section |
| A definition that is not exported was deleted and head has no references to it | `Structural` ("dead code removal") | Details section |
| A condition, operator, call, literal, `return`/`throw` or default parameter value changed; a statement was inserted or deleted | `Behavioral` | Review-first list |
| A new definition was added (`Inserted`) | `Behavioral` | Review-first list |
| The body changed during a move (within or across files) | `max(Structural, category of the inner changes)` | By the inner change |
| Python module-level code changed (it runs at import time) | `Behavioral` | Review-first list |
| An import declaration was added, removed or changed (except adding/removing a side-effect import, which is `Behavioral`) | `Structural` | Details section |
| A definition that is not exported was deleted but head still references it | `Behavioral` + `DanglingReference` evidence | Review-first list + annotation |
| An exported definition was deleted, renamed or lost its `export` | `BreakingApi` | Red warning + annotation |
| An exported definition's signature changed incompatibly (§6.8) | `BreakingApi` | Red warning + annotation |
| An exported definition moved to another file, something imports it from the old path, and there is no re-export | `BreakingApi` | Red warning + annotations on the dangling references |
| A member was removed from an exported interface/type, a member's type changed, or an optional member became required | `BreakingApi` | Red warning |
| Go: an exported field of an exported struct, or a method of an exported interface, was removed or changed | `BreakingApi` | Red warning |
| Go: a method was added to an exported interface that code outside the package can implement (it has no unexported method) | `BreakingApi` | Red warning |
| Go: a field was added to a struct; any change to an unexported member, or to a type that is not exported | `Structural` | Details section |
| Go: a struct field tag changed (`json:"name"`) | `Behavioral` | Review-first list |
| Rust: a `pub` field or a variant of an exported struct, enum or union was removed or changed; its header changed (generics, `where` clause); a `pub` field was narrowed (`pub` → `pub(crate)`); a public tuple field moved | `BreakingApi` | Red warning |
| Rust: a field was added to an exported struct that code outside the crate can build with a literal (every field `pub`, not `#[non_exhaustive]`), or a variant to an exported enum that is not `#[non_exhaustive]` (exhaustive `match`es break) | `BreakingApi` | Red warning |
| Rust: an exported type lost a derived trait (`#[derive(Clone)]`) or became `#[non_exhaustive]` | `BreakingApi` | Red warning |
| Rust: an exported trait gained a required item (a method without a default body, an associated type, a constant without a default, a supertrait), or a method lost its default body | `BreakingApi` | Red warning |
| Rust: a name re-exported with `pub use` is no longer re-exported (`pub use a::{b, c}` → `pub use a::b`) | `BreakingApi` | Red warning |
| Rust: an attribute of a type or member changed (`#[serde(rename = "x")]`), an explicit discriminant changed, or variants were reordered | `Behavioral` | Review-first list |
| Rust: a private field was added or changed in a struct that cannot be built with a literal outside the crate; a field was made more visible; a variant was added to a `#[non_exhaustive]` enum; any change to a type that is not exported | `Structural` | Details section |

**What "exported" means:**
- **TS/JS:** `export function/class/const/interface/type`, `export default`, `export { a, b as c }` lists (resolved to definitions in the same file), `export * from` / `export { x } from` re-exports, CommonJS `module.exports = ...` / `exports.x = ...` (best effort).
- **Python:** if the module has `__all__`, only the names it lists; otherwise the module-level names that do not start with `_`. Methods of exported classes that do not start with `_`, and dunder methods (`__init__`, `__call__`...), are public API too.
- **Go:** names that start with an upper-case letter. A method is exported when both its name and its receiver type are (`func (c *Client) Do` is `Client.Do`). Struct fields and interface methods follow the same rule, member by member (table above). Go structs are types without behavior of their own, so a change to one is judged by its members, like an interface, not as a statement change.
- **Rust:** items with an unrestricted `pub` whose enclosing inline modules are all `pub`; `pub(crate)`, `pub(super)` and `pub(in path)` keep an item inside the crate. A method of an inherent `impl Type` needs its own `pub` and a public type; a method of `impl Trait for Type` is exported when the type is; the items of a public trait are exported with it. `macro_rules!` is exported with `#[macro_export]`. `pub use` re-exports names. Structs, enums and unions are judged member by member, like Go structs (table above). Whether a file's module is reachable from the crate root is not checked yet: every file is treated as a public module (Phase 11b).

**Package API (with a call graph):** "exported" above is per module. Inside a package, an internal module's exports are not API: nobody outside the repository can import them, and references inside it would make the change dangling (§7.4). So after the call graph is built, a `BreakingApi` change that leaves no dangling references is demoted to `Structural` when its symbol is not package API. Its breaking evidence becomes `Structural` and is marked "(not part of the package API)". A symbol is package API unless:
- it is in a test file (§7.6);
- it is in a Python module with a `_private` path component (`pkg/_utils.py`; `__init__.py` does not count), and no public package re-exports it;
- it is in a TS/JS package whose `package.json` entry was mapped to a source file (§7.6), and that entry exposes neither the symbol, its class, nor its file (through `export *`);
- it is in a Go file of `package main`, or below an `internal/` directory (only its own module can import it) or a `testdata/` directory (ignored by the go tool).

TS/JS code outside such a package (an application, or an entry that could not be mapped) keeps the module-level rule. `blastree diff` and the browser extension have no call graph, so they keep it too. The rule came from the regression set (§12.6).

**Local rename rule:** all `Updated` actions inside a definition change one identifier into another. The change is `Structural`, with `LocalRename` evidence, when all of these hold:
1. The old → new name mapping is consistent and one-to-one (bijective).
2. Every old name is bound inside the definition: a parameter; `let/const/var`; a Python assignment target, `for` target, `except ... as`, or comprehension variable; a Go `:=` target (including `for k, v := range`, `case v := <-ch` and `switch t := x.(type)`), `var` or `const` name; a Rust `let` or `for` pattern, closure parameter or `match`/`if let` pattern binding.
3. The new name is not used for another binding in the old definition.

**Parameter name exception:** in TS/JS, Go and Rust parameter names are not part of the API (`Structural`). In Python, renaming a parameter of an exported function that is not positional-only (before `/`) breaks callers that pass keyword arguments → `BreakingApi`.

### 6.8. Signature Compatibility Rules (exported functions and methods)

| Old → new | Result |
| :--- | :--- |
| A **required** parameter added at any position | Breaks |
| A parameter removed (with no `Rest`/`KeywordRest` in the new signature to absorb it) | Breaks |
| The order of positional parameters changed | Breaks |
| An optional parameter became required | Breaks |
| A TS parameter type changed (no variance analysis; conservative; types are compared by subtree hash, so `{a: T, b: U}` and `{ a: T; b: U }` are the same type) | Breaks (the evidence notes "compatibility not analyzed") |
| A TS explicit return type changed | Breaks |
| Synchronous → `async` or generator (or the reverse) | Breaks |
| Python: a parameter's kind changed (positional → keyword-only etc.) | Breaks |
| Python: a parameter that is not positional-only was renamed | Breaks |
| An optional/defaulted parameter added **at the end** | Does not break |
| A required parameter became optional | Does not break |
| A `Rest` / `KeywordRest` parameter added | Does not break |
| A TS parameter renamed | Does not break |
| Only the body changed | Does not break (may be `Behavioral` by the body) |

**Go** has no optional, default or keyword parameters, and arguments bind by position only. So its rules are positional: a parameter added, removed or retyped at any position breaks (Go has no implicit conversions; types are compared by subtree hash); a renamed parameter does not. A final variadic parameter (`...T`) may be added, since calls keep compiling, but not removed or retyped. A result type is compared as the list of its types without names (`(n int, err error)` = `(int, error)`, `int` = `(int)`): changing it breaks; adding a result where there was none does not break calls; removing one does. Receiver and type parameter changes are not analyzed yet.

**Rust** uses the same positional rules: nothing is optional and arguments bind by position. The receiver is a parameter named `self` typed by how it is taken (`self`, `&self`, `&mut self`; `mut self` is `self`, since `mut` only makes the binding mutable), so changing it breaks callers, and removing it (a method becomes an associated function) breaks them too. A return type is compared by subtree hash; removing it breaks; adding one where there was none does not. `async` added or removed breaks. Generic parameters, lifetimes and `where` clauses are not analyzed yet.

For exported classes: deleting or renaming a public method breaks, and the rules above apply to public method and constructor signatures. Private members (`#x`, `private`, Python `_x`) are excluded.

### 6.9. Line Attribution and Noise Ratio

The pull request comment's statistic "79% of the 480 changed lines are cosmetic or moves" is computed as follows:

1. For every file analyzed on the AST, a line diff is taken between the base and head contents (`similar` crate, Myers; deterministic).
2. Every added line (head line number) and deleted line (base line number) is:
   - **semantic** if it intersects the span of a non-cosmetic node action (`Inserted`, `Deleted`, `Updated` and inner `Behavioral`/`BreakingApi` evidence);
   - otherwise **structural** if it intersects the span of a moved or renamed node;
   - otherwise **cosmetic**.
3. `noise_ratio_percent = floor(100 × (cosmetic + structural) / total)`.

With this method, in a function whose 100 lines were reformatted but whose single condition changed, only the condition's line counts as semantic.

> **Limit:** a line diff knows nothing of moves. When a method moves to the top of its class, Myers may show the methods in between, rather than the moved one, as deleted and re-added; those lines intersect no action and count as cosmetic. The noise ratio (`cosmetic + structural`) is unaffected; only the split between the two changes.

---

## 7. Call Graph and Blast Radius

### 7.1. Indexing

- `blastree-git` provides, in memory, the contents of every supported and non-excluded file in the head tree (`Vec<(path, contents)>`); `blastree-graph` never touches the file system. `package.json`, `pnpm-workspace.yaml`, `tsconfig.json`, `jsconfig.json` and `go.mod` arrive as text in `project_files`.
- Files reach `blastree-graph` parsed (`ParsedFile`). Unchanged files are parsed once; for changed files, the head parse from the diff stage is reused. Reference resolution runs in parallel per file with `rayon` (the `parallel` feature); results are merged in file path order.

**Graph:** a compact adjacency list of its own (node indices, edges deduplicated with a `BTreeMap`, each node's callers in key order). `petgraph` is not needed: the graph is used only for BFS over incoming edges, and the deterministic order is maintained by hand. An edge `A → B` means "A depends on B (calls, instantiates, renders, inherits from, or uses it as a value or a type)".

- Edges come only from **usage** references (`Call`, `New`, `JsxElement`, `Decorator`, `ValueRef`, `Extends`, `TypeRef`). `Import`/`ReExport` references are not edges (otherwise every file's `<module>` would be a caller of every symbol it imports); they feed only the binding table, dangling reference detection and test coverage.
- Self-edges (recursion) are not added.

- Nodes are deduplicated by qualified name: `A.render` and `B.render` in the same file are separate nodes.
- Every file has a `<module>` node (module-level calls and route registrations come from it).
- TS overload signatures (`function_signature`) are merged into one node; an anonymous `export default` expression is named `default`.
- Several references between the same pair collapse into one edge; the highest confidence is kept.

### 7.2. Module Resolution

**TypeScript / JavaScript**
1. Relative specifiers (`./`, `../`): in order, the exact path; the extensions `.ts .tsx .d.ts .js .jsx .mjs .cjs .mts .cts`; `/index.(ts|tsx|js|jsx)`. When the specifier ends with `.js/.mjs/.cjs/.jsx`, the TS counterpart (`.ts/.mts/.cts/.tsx`) is tried too (the ESM TypeScript pattern).
2. Non-relative specifiers: `compilerOptions.paths`, then `baseUrl`, of the nearest `tsconfig.json`/`jsconfig.json` above the importing file (JSONC: comments and trailing commas tolerated; an in-repo `extends` chain is followed). Then the packages of the repository's workspaces (monorepos): `@acme/core` and `@acme/core/money` resolve to the source files of the workspace package named `@acme/core`. If all of that fails, the specifier is taken to be an external package (no edge).
3. Barrel re-exports (`export * from`, `export { x } from`) are followed for at most 5 levels.
4. CommonJS `require("./x")` is treated as a `Namespace` import, best effort.

**Python**
1. Source roots: `python.source_roots` (default: the repository root and `src/` if it exists).
2. `from .mod import x` is relative to the file's package; `from pkg.mod import x` → `<root>/pkg/mod.py` or `<root>/pkg/mod/__init__.py`.
3. `from pkg import mod` is ambiguous (`mod` may be a submodule or a name in `__init__.py`); the submodule is tried first, then the name.
4. `import pkg.mod as m` followed by `m.f()` → resolved as a qualified call.
5. Names re-exported through `__init__.py` are followed like a barrel.

**Go**
1. A package is a directory. Every `go.mod` declares a module: its `module` path maps to the directory of the `go.mod`. `replace` directives whose target is a directory inside the repository (`=> ./tools`) map their module path too.
2. An import path resolves to `<module directory>/<rest of the path>` through the module with the longest matching path (nested modules win). It must name a directory with at least one non-test `.go` file. Paths outside every module (the standard library, dependencies) are external packages.
3. Unqualified names are looked up in the same file, then in the other files of the package (the same directory and `package` clause; test files see the other test files, non-test files do not see test files), then in dot imports (`import . "m"`).
4. `pkg.Name` resolves `pkg` through the file's imports; only exported names of the package's non-test files match.

**Implementation details**
- `paths` patterns contain at most one `*`; when several patterns match, the one with the longest prefix wins, as in tsc. Targets are relative to `baseUrl`, or, without `baseUrl`, to the directory of the tsconfig that defines `paths`. `extends` is followed only for in-repo relative paths (at most 10 levels; in the array form the last element is the nearest base); package bases such as `@tsconfig/node18` are ignored. A tsconfig that cannot be parsed becomes a warning.
- tsconfig scope: a tsconfig applies to the files below its directory, and the nearest one wins, as each package of a monorepo has its own; in a directory with both, `tsconfig.json` wins over `jsconfig.json`. `[typescript] tsconfig` (§9) names one config that applies to every file instead.
- Workspaces: the `workspaces` field of a `package.json` (an array, or an object with a `packages` array) and the `packages` list of a `pnpm-workspace.yaml` declare them, as globs relative to the declaring file (`*` does not cross `/`; a leading `!` excludes). As in npm and pnpm, a pattern `p` is matched as `p/package.json`, so `!**/test/**` also excludes a package directly in a `test` directory. Every `package.json` with a `name` in a matching directory, other than the declaring one, is a workspace package; when two share a name, the first path wins and a warning is given.
- Workspace package files: a subpath (`.` for the package itself, `./money`) is looked up in `exports` (an exact key, else the `*` pattern with the longest prefix; every target string under the conditions is a candidate, `null` gives none). Without a match, the main entry tries `source`, `module`, `main`, `types` and `typings`, then `src/index` and `index`; another subpath tries the path itself, then the same path under `src/`. A target in a build directory maps back to its source as for package entries (§7.6): `./dist/esm/index.js` and `./dist/types/index.d.ts` → `src/index.ts`.
- Python: `import a.b` binds `a` locally; a call `a.b.f()` descends from package `a` into submodule `b`. Directories without `__init__.py` count as namespace packages. When a name is looked up in a module, the order is: submodule, module-level definition, an import binding in that module (an indirect step), modules of `from m import *` (an indirect step).
- Go: an import binds the name of the last path element, skipping a major version (`gopkg.in/yaml.v3` → `yaml`, `github.com/a/b/v2` → `b`), unless it has an alias; `_` imports bind nothing. A `go.mod` without a `module` line becomes a warning. A module declared by a `go.mod` wins over a `replace` of the same path.
- Every indirect step, including barrels, Python import chains and inheritance, is followed for at most 5 levels.
- **Relative** imports that resolve to no file are counted as `unresolved_imports`; non-relative ones are taken to be external packages and not counted. In Go, an import path inside one of the repository's modules counts as relative, as does an import of a workspace package in TS/JS.

### 7.3. Edge Resolution and Confidence Levels

| Reference form | Resolution | Confidence |
| :--- | :--- | :--- |
| `foo()`, `new Foo()`, `<Foo/>`, `@foo`, `foo` as a value — a single definition in the same file | Same file | `Exact` |
| The same forms — `foo` bound by an explicit import and the definition found in the target file | Direct import | `Exact` |
| `ns.foo()` — `ns` is a namespace/module import | Direct import | `Exact` |
| `this.foo()` / `self.foo()` — `foo` is in the enclosing class | Same file | `Exact` |
| The import was resolved through a barrel re-export chain | Indirect | `SameModule` |
| `this.foo()` / `self.foo()` — `foo` is in a resolved base class | Inheritance | `SameModule` |
| The import path could not be resolved (an alias etc.), but the directory the specifier points to has a single `foo` definition | Fallback | `SameModule` |
| `obj.foo()` — the type of `obj` is unknown | Methods named `foo` across the repository | `Heuristic` |
| Unqualified `foo()` not resolved by the above, several `foo`s across the repository | Name match | `Heuristic` |

**Guard against heuristic explosion:** no edges are created for dynamic calls whose candidates exceed `graph.heuristic_candidate_limit` (5 by default), or whose name is on the stoplist (`get`, `set`, `map`, `filter`, `push`, `then`, `catch`, `toString`, `append`, `update`, `__init__`... + `graph.stoplist_extra`); their number is added to `stats.unresolved_dynamic_calls`. Calls with no candidate at all in the repository (`console.log`, `JSON.parse`, the built-in `print`) are not counted: they are not unresolved, they are calls outside the repository.

**Resolving qualified names:** `a.b.c.f()` is resolved left to right. The first segment: `this`/`self`/`cls` → the enclosing class; `super` → the first resolved base class of the enclosing class (indirect); anything else → a definition in the same file or an import binding. Every later segment is an export/submodule of a module or a member of a class (a member inherited from a base class counts as indirect). If the chain has an indirect step anywhere the confidence is `SameModule`, otherwise `Exact`.

**When the heuristic applies:**
- Only call-shaped references (`Call`, `New`, `JsxElement`, `Decorator`) take part in heuristic matching. Unresolved `ValueRef`, `Extends` and `TypeRef` references produce no edge; otherwise every local variable passed as an argument would be linked to functions of the same name.
- Qualified calls on an object of unknown type (`obj.foo()`, `this.repo.save()`, `make().run()`) are linked to **methods** named `foo` across the repository; unresolved unqualified calls to **top-level** functions/classes of the same name in other files.
- No heuristic is attempted when the name, or the first segment of the qualifier, is imported from a module outside the repository (`import axios from "axios"; axios.get()`).
- No heuristic is attempted when a module in the repository was resolved but does not provide the name (and did not in base either).

> In TS/JS and Python a function in one file cannot be called from another without being imported. `SameModule` therefore does not mean "a name match in the same folder", as in the draft, but "resolved through an indirect path". In package-scoped languages such as Go and Java, a name found in another file of the same package is also `SameModule`; a name in the same file, or behind an explicit import (`pricing.Total()`), is `Exact`.

**TypeScript type references:**
- A type name in a type position is a `TypeRef` reference: parameter, return, variable and field annotations, type arguments (`Promise<Order>`), union and tuple members, `as`/`satisfies` targets, interface members and type alias bodies. `ns.Order` (`nested_type_identifier`) is one reference with the qualifier `ns`, resolved like `ns.f()`.
- Not references: a declared name (`interface Order`, `type Order =`, `class Order`), a type parameter in scope (`<T>` of an enclosing function, class, interface, type alias or signature), the key of a mapped type (`[K in keyof T]`) and a name bound by `infer` in the enclosing conditional type. The head type of an `implements` or interface `extends` clause stays an `Extends` reference; its type arguments are type references. `new Map<K, V>()` is a `New` reference to `Map`. Built-in types (`string`, `number`) are keywords, not names.
- A `TypeRef` is resolved like a `ValueRef`: through the same file, imports (`import type` included), barrels and namespace imports; unresolved, it produces no edge (no heuristic). The resolver does not tell the type and value namespaces apart: a type and a value of the same name in one scope share a node.
- So the users of a type enter its blast radius: a change of category `BreakingApi` to an exported interface or type (a deleted or updated member, §6.6) is a seed, and every symbol whose signature, fields or body names the type is affected (hop 1), with their callers behind them. A type deleted or renamed while head still names it gives a dangling reference at every use, not only at the import. Type changes that stay `Structural` (an added member, or a `BreakingApi` change demoted by the package API rule of §6.7) are not seeds, as before.

**Python type references:**
- A name in an annotation is a `TypeRef` reference: parameter, return and variable annotations (class attributes included), their subscripts (`list[Order]`, `Optional[Order]`, `Order | None`) and the right side of a `type Alias = ...` statement. `models.Order` is one reference with the qualifier `models`. A string annotation holding a plain dotted name (`-> "Order"`, `list["models.Order"]`) is a forward reference, read the same way; any other string is not a name.
- Not references: a call inside an annotation (`Annotated[int, Field(gt=0)]`: `Field` is a `Call`), a base class (an `Extends` reference), the name declared by `type Alias = ...` and a PEP 695 type parameter in scope (`def first[T]`, `class Box[T]`, `type Pair[T] = ...`). A `type` statement is not a definition: its references belong to the enclosing scope, usually `<module>`.
- Resolution is as in TypeScript: like a `ValueRef`, with no heuristic. `Optional` or `list` resolve to nothing in the repository and produce no edge.

**Go type references:**
- A type name in a type position is a `TypeRef` reference: field, parameter, result and variable types, map, slice, channel, pointer and function types, type arguments, type assertions (`v.(Order)`), `make([]Order, n)`, interface method signatures and the right side of a type declaration or alias. `models.Order` (`qualified_type`) is one reference with the qualifier `models`, resolved like `models.F()`.
- Not references: the declared name (`type Order struct`), the type of a composite literal (`Order{}` is a `New` reference), an embedded field or embedded interface (an `Extends` reference), a method's receiver type (the method already belongs to it) and a type parameter in scope, including those a generic receiver declares (`func (l *List[T]) Push(v T)`).

**Go specifics:**
- **Receivers:** in `func (c *Client) Do()`, `c.helper()` resolves to the method `Client.helper`, which may be declared in any file of the package (`SameModule` from another file). Go has no `this`; the receiver is an ordinary name, so `this`/`self`/`super` get no special meaning.
- **Embedded fields** (`type Server struct { Handler }`) and embedded interfaces act like base classes: their promoted methods are inherited members.
- **Build variants:** when the package declares the same name in several files (`open_linux.go`, `open_windows.go`), a reference gets an edge to each of them; build constraints are not evaluated.
- **No unqualified heuristic:** an unqualified name that is not in the package is a builtin (`len`, `append`) or a local variable; it cannot name a function of another package, so it never gets a heuristic edge. Calls on variables of unknown type (`e.Total()`) are matched to methods as in the other languages.
- Any named Go type can have methods (`type Celsius float64`), not only structs and interfaces.

### 7.4. Deleted Symbols: Ghost Nodes and Dangling References

The graph is built from the head tree, but a symbol that was deleted, renamed or moved to another file has no definition in head. Therefore:

1. For every such change a **ghost node** is added under the old key `(old_file_path, old_symbol)`.
2. References in head that cannot be resolved in the head symbol table are also resolved against the base symbol table; every reference that resolves to a ghost node is a **dangling reference** and is added as an edge into the ghost node.
3. Dangling references are hard evidence of breakage: a `DanglingReference` evidence is added to the change and a `failure` annotation is written at every reference location (§10.5).
4. Callers whose imports were updated are ordinary callers of the new node (the moved or renamed symbol).

**Implementation details**
- The base symbol table is built by overlaying the base versions of the files the pull request changed or deleted on top of the head table. Bindings (imports) are read from the head file, definitions in the same file from the file's base version.
- A symbol resolved in base counts as a dangling reference only if it was **removed**: it is not in head, or (in TS/JS) it is no longer exported. If it still stands in head, exported, that is a limit of the resolver; no false breakage is reported.
- The line `import { slugify } from "../utils"` itself is also a dangling reference location (it produces no edge); a `slugify(...)` call is both a location and an edge into the ghost node. A stale `export { x } from "./y"` in a barrel is also a dangling reference.
- **Category promotion:** every change whose base symbol is still referenced from head becomes at least `BreakingApi` if the symbol was exported in base, otherwise (e.g. a Python `_private` function imported from another file) at least `Behavioral`. So an exported cross-file move, which phase 2 provisionally counts as `Structural`, rises to `BreakingApi` when something still imports from the old path; if the old file re-exports it, the reference resolves through the barrel and the move stays `Structural`.
- A single summary `DanglingReference` evidence is added to the change: "`slugify` is still referenced from src/pages/post.ts:1, src/pages/post.ts:4" (at most 5 locations, the rest as "and N more"). The evidence's line fields are empty because the locations are in other files; all of them are in `BlastRadius.dangling_references`. When the diff has already added line evidence for the same file (a deleted private definition), only the locations in other files are listed.

### 7.5. Reverse BFS and Confidence Propagation

- **Seeds:** changes with category `Behavioral` or `BreakingApi` that have a symbol (the ghost node for deleted/moved/renamed ones).
- A layered BFS over incoming edges (`Direction::Incoming`); maximum depth `graph.max_depth` (5 by default).
- For every node the **first layer reached** (the smallest hop) is recorded; when the same layer is reached by several paths, the highest chain confidence wins, then the lexicographically smallest call chain (deterministic).
- Chain confidence = `min()` of the edges in the chain.
- Results are split into "Definitely affected" (`Exact`/`SameModule`) and "Possibly affected" (`Heuristic`); test files are listed separately as "Affected tests".
- The BFS starts from the change's head node and (if different) from the ghost node at its base key together; a renamed symbol's updated and dangling callers thus appear in a single blast radius. `changed_symbol` is the head key, or the base key for deleted symbols.
- The call chain (`call_chain`) is the qualified names from the affected symbol to the changed symbol. Among chains of equal confidence, the choice follows the lexicographic order of the full keys (file path + name).

### 7.6. Entry Points and Test Files

**Test file patterns (default, replaceable with `tests.patterns`):** `**/*.test.{ts,tsx,js,jsx,mjs,cjs}`, `**/*.spec.{ts,tsx,js,jsx,mjs,cjs}`, `**/__tests__/**`, `**/test_*.py`, `**/*_test.py`, `**/tests/**`, `**/conftest.py`, `**/*_test.go`.

**Entry point rules:**

| Kind | Default detection rule |
| :--- | :--- |
| `HttpRoute` | Python decorators: `@<x>.get/post/put/patch/delete/route/api_route` (Flask, FastAPI, blueprint/router). TS/JS: a handler passed as a value in a `<app\|router\|server>.<get\|post\|put\|patch\|delete\|all\|use\|route>(path, handler)` call. Next.js: `GET/POST/PUT/PATCH/DELETE` exported from `app/**/route.(ts\|js)` files; the default export of `pages/api/**`. Go: the last argument (a function name or literal) of a `<x>.<HandleFunc\|Handle\|GET\|Get\|POST\|Post...>(pattern, ..., handler)` call whose first argument is a string path (`"/users"`, or `"GET /users/{id}"` as in Go 1.22): `net/http`, gorilla/mux, gin, echo, chi, fiber. |
| `Main` | Python: the `<module>` of a file containing an `if __name__ == "__main__":` block; a module-level function named `main`. TS/JS: the `<module>` of `package.json` `bin` files. Go: `func main` in `package main`. |
| `ScheduledJob` | `@<x>.task`, `@shared_task`, `cron.schedule(expression, handler)`, Go `<x>.AddFunc(spec, handler)` (robfig/cron). |
| `PublicPackageExport` | Exports of package entry files: `package.json` `main`/`module`/`exports` (resolved to a source file), the top-level package `__init__.py` in Python, the package in the directory of a `go.mod` in Go (unless it is `package main`). **Not every export of every module is an entry point**; otherwise the risk score of a library would saturate at 100 on every pull request. |
| `Configured` | `.blastree.toml` → `[entry_points] files / decorators / call_patterns`. |

**Implementation details**
- `package.json` (at the root or in subdirectories): the `<module>` of `bin` files is `Main`; the exports of the `main`/`module`/`exports` files (every string value, including nested conditional export objects) are `PublicPackageExport`. Build output paths are mapped back to sources: first the path itself and its extensionless form are tried in TS order, then a `dist/`, `distribution/`, `lib/`, `build/` or `out/` prefix (and an `esm/`, `cjs/`, `mjs/` or `types/` folder right after it) is replaced with `src/` or `source/` (`dist/index.js` → `src/index.ts`, `distribution/index.js` → `source/index.ts`); a declaration file loses its whole extension (`dist/index.d.ts` → `src/index.ts`). The entry files, the files they reach through `export *`, and every `PublicPackageExport` symbol form the package API of §6.7. Re-exports of the entry file are followed: the exports of a target file opened with `export * from`, and the symbols opened with `export { x } from`, become `PublicPackageExport` as well.
- Go: the exported top-level names of the non-test files at a module's root directory become `PublicPackageExport`.
- A Python top-level package is an `__init__.py` directly below a source root. Its top-level exports, and the symbols its import bindings not starting with `_` resolve to, become `PublicPackageExport` (`from .pricing import total` → `pricing.total`).
- The `<module>` and exports of a file matching the `[entry_points] files` glob; a definition decorated with one of `decorators` (e.g. `app.route`); and a handler passed as the last argument to a `call_patterns` call (e.g. `app.get`; resolved if a name, the symbol containing the call if an inline function) become `Configured`.
- When a node matches several rules, the first kind assigned stays (language hints, configured rules, `package.json`, Python packages, in that order).
- Test patterns match with `*` not crossing a `/` (`**` crosses directories); `**/tests/**` also covers a `tests/` directory at the root.

### 7.7. Deterministic Risk Score (0–100)

All calculations use **integer arithmetic** (no floating-point differences across platforms).

1. **Change points:** **+25** for each `BreakingApi` change, **+8** for each `Behavioral` change.
2. **Caller points:** the affected symbols in the blast radii of all seeds are **deduplicated globally** (a symbol affected by several changes is counted **once**, with the smallest hop and the highest confidence). **Symbols in test files score nothing.**

   | | `Exact` / `SameModule` | `Heuristic` |
   | :--- | :---: | :---: |
   | hop = 1 | +4 | +2 |
   | hop ≥ 2 | +2 | +1 |

3. **Entry point points:** **+10** for each distinct affected (or directly changed) entry point.
4. **Test coverage multiplier:** if every seed's blast radius contains at least one test file (or a test file changed in the pull request references the seed directly), `score = floor(raw × 85 / 100)`.
5. `score = min(100, score)`.

**Risk bands:** 0–29 **Low**, 30–69 **Medium**, 70–100 **High**.

**Clarifications:**
- When deduplicating callers, the smallest hop and the highest confidence are chosen independently (a symbol affected at hop 2 `Exact` by one seed and at hop 1 `Heuristic` by another counts as hop 1 `Exact`).
- A "directly changed entry point" is a seed node that is itself an entry point.
- The test coverage multiplier applies only when **every** seed is covered. Coverage: the seed's blast radius (within `max_depth`) contains a test file symbol, or a test file changed in the pull request imports the seed directly. With no seeds the multiplier does not apply.
- The order of `breakdown`: `breaking_change`, `behavioral_change`, `direct_caller`, `indirect_caller`, `possible_direct_caller`, `possible_indirect_caller`, `entry_point`, `test_coverage`, `cap`; items with a count of 0 are not written.

**Example:** 1 `BreakingApi` + 2 `Behavioral` → 25 + 16 = 41. Distinct affected symbols: 3 definite hop-1 (12), 1 possible hop-1 (2), 4 definite hop≥2 (8), 1 entry point (10) → raw 73. All seeds are covered by tests → ⌊73 × 85 / 100⌋ = **62/100 — Medium Risk**. The report shows every item in its `breakdown` field.

---

## 8. Multi-Language Support Strategy

- **Phase 1 languages:** TypeScript/TSX/JavaScript (the two languages of `tree-sitter-typescript` + `tree-sitter-javascript`; one adapter family, since their node kinds are largely shared) and Python (`tree-sitter-python`).
- **Go** (`tree-sitter-go`, Phase 7): the parser, canonicalization, the diff rules and the call graph (§7.2, §7.3): `go.mod` module paths, a package as a directory, `SameModule` for calls between the files of one package, `Exact` through imports.
- **Rust** (`tree-sitter-rust`, Phase 11): 11a adds the parser, canonicalization and the diff rules; Rust files enter the call graph with same-file edges and name-based `Heuristic` edges only. 11b adds module resolution (`mod`, `crate::`, `super::`, Cargo workspaces), the package API rule, a rustfmt corpus and Rust pull requests in the regression set.
- **Later expansion languages:** Java. In package-scoped languages (Go, Java), resolution within the same package is `SameModule`.
- **Tree-sitter version compatibility:** the grammar crates must lie within the ABI range supported by the core `tree-sitter` crate; versions are pinned together in the workspace, and a smoke test checks that every grammar loads.
- **Files outside the AST:** Markdown, YAML, JSON and unsupported languages are not skipped silently; the report lists them transparently, with line statistics, in a "files not analyzed on the AST" section.

**TS/JS definition forms (the adapter must recognize them):**
`function_declaration`, `generator_function_declaration`, `class_declaration` + `method_definition`, `abstract_class_declaration`, `interface_declaration`, `type_alias_declaration`, `enum_declaration`, a `variable_declarator` inside `lexical_declaration`/`variable_declaration` whose value is an `arrow_function`/`function_expression`/`class` (e.g. `export const Price = () => ...` — most React components), class fields whose value is an arrow function (`public_field_definition`/`field_definition`), `export_statement` wrappers and `export default`.

**Python definition forms:** `function_definition`, `class_definition` and the `decorated_definition` wrapping them (decorators are part of the definition; a decorator change is a change of the definition and is used for entry point detection).

**Go definition forms:** `function_declaration`; `method_declaration`, named `Receiver.Method` after its receiver type (`(c *Client)`, `(l *List[T])` → `Client`, `List`), although it is not nested in the type; each `type_spec` and `type_alias` of a `type` declaration (a struct type is a class, an interface type an interface, anything else a type alias; the `type` keyword and a group's parentheses are a definition wrapper, §6.6). Struct fields and interface methods are members, not definitions. Package-level `var` and `const` are module-level code, as in Python and TS/JS. Doc comments are ordinary comments (trivia).

**Rust definition forms:** `function_item`; `struct_item`, `enum_item` and `union_item` (classes); `trait_item` (an interface) with its methods as `Trait.method`, with or without a default body; `type_item` (a type alias); `macro_definition` (a function); the methods of `impl Type` and `impl Trait for Type` as `Type.method`, although they are not nested in the type; inline `mod name { .. }` modules give a path prefix (`api.handler`). Each definition includes its attributes (§6.2). Fields and variants are members, not definitions. `const`, `static` and `impl` headers are module-level code. Doc comments are ordinary comments (trivia).

---

## 9. CLI and Configuration

### 9.1. Commands

```text
blastree analyze [--repo <path>] [--base <rev>] [--head <rev> | --working-tree]
                 [--format terminal|json|markdown|sarif] [--output <file>]
                 [--out-json <file>] [--out-markdown <file>] [--out-sarif <file>]
                 [--config <file>] [--fail-on-breaking] [--max-risk-score <0-100>]
                 [--max-blast-depth <n>]

blastree diff <old-file> <new-file> [--format ...]       # Two files; no call graph

blastree github [--event-path <path>] [--token-env GITHUB_TOKEN] [--no-comment] [--no-annotations]
                [--repo] [--config] [--fail-on-breaking] [--max-risk-score] [--max-blast-depth]
                [--format ...] [--output] [--out-json] [--out-markdown] [--out-sarif]
                                                          # Action mode: comment + check run + annotations

blastree --version
```

- `--base` defaults to the branch `origin/HEAD` points to; failing that `main`, then `master`. The comparison is always made against `merge-base(base, head)`.
- `--head` defaults to `HEAD`. `--working-tree`: head = the current state of the working directory (including uncommitted changes and untracked files not in `.gitignore`).
- `--format` is the format written to stdout (default `terminal`); `--output` redirects it to a file; the `--out-*` flags produce additional files in the same run. The terminal format contains no colors (snapshot and log friendly).
- `--max-blast-depth` is at least 1; `--max-risk-score` outside 0–100 is an argument error (exit code 2).
- Errors are written to stderr as `blastree: error: <message>`; gates that fire are explained with a `blastree: gate failed: ...` line.
- `diff`: both files are parsed under the same display path (the path given for the new file), so they are matched as two versions of one file. There is no call graph; risk is computed from change counts only (`breaking_change`, `behavioral_change`). `.blastree.toml` is not looked up automatically; `[analysis]` and `[report]` apply only when `--config` is given. The exit code involves no gates (0 or 2).

### 9.2. Exit Codes

| Code | Meaning |
| :---: | :--- |
| `0` | The analysis succeeded and none of the enabled gates fired. |
| `1` | An enabled gate fired: `BreakingApi` was found while `fail_on_breaking = true`, **and/or** `risk.score > max_risk_score` while `max_risk_score` is set. The two gates are independent; both are off by default. |
| `2` | An invalid argument or configuration, a git read error or a runtime error. (`clap`'s argument error code is also 2.) |

### 9.3. Configuration File (`.blastree.toml`)

Looked up at the repository root (or `--config`; an error if the given file does not exist). Unknown keys and out-of-range values (`max_risk_score > 100`, `max_depth = 0`) are errors (exit code 2). Every key not given uses its built-in default. `[gates]` values are combined with the CLI flags: `fail_on_breaking` is on if the flag **or** the file turns it on; `--max-risk-score` overrides the value in the file.

```toml
[analysis]
max_file_bytes = 1048576
max_nodes = 50000
exclude = ["**/generated/**"]     # Added to the default exclusions
default_excludes = true           # false: turn the default list off

[graph]
max_depth = 5
heuristic_candidate_limit = 5
stoplist_extra = ["handle"]

[gates]
fail_on_breaking = false
max_risk_score = 85               # If not given, the risk gate is off

[tests]
patterns = ["**/*.test.ts", "tests/**"]   # If given, replaces the defaults

[entry_points]
files = ["src/server.ts"]
decorators = ["app.route", "router.get"]
call_patterns = ["app.get", "router.post"]

[typescript]
tsconfig = "tsconfig.json"

[python]
source_roots = [".", "src"]

[report]
show_cosmetic = false
max_comment_chars = 60000
```

### 9.4. Order of Precedence

CLI flag > Action input > `.blastree.toml` > built-in defaults.

`action.yml` takes its inputs as environment variables (never interpolated directly into the script, so there is no shell injection) and turns them into CLI flags. An input left empty (`max-risk-score: ""`) produces no flag, so the `.blastree.toml` value stays in effect. `fail-on-breaking: "false"` does not turn off `fail_on_breaking = true` in the file (the flag can only turn it on).

---

## 10. GitHub Integration and Reporting

### 10.1. Example Workflow in the User's Repository

```yaml
name: Blastree
on:
  pull_request:
    types: [opened, synchronize, reopened]

permissions:
  contents: read
  pull-requests: write
  checks: write
  security-events: write   # Only if SARIF is uploaded

jobs:
  blastree:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v5
        with:
          fetch-depth: 0          # The full history is required for merge-base
      - uses: <owner>/blastree@v1
        with:
          github-token: ${{ secrets.GITHUB_TOKEN }}
          fail-on-breaking: "false"
          max-risk-score: "85"
          max-blast-depth: "4"
          enable-annotations: "true"
          sarif-output: "blastree.sarif"
      - uses: github/codeql-action/upload-sarif@v4   # Optional
        if: always()
        with:
          sarif_file: blastree.sarif
```

- Uploading SARIF is a separate step; Blastree only produces the file. Code Scanning in private repositories requires a GitHub Code Security (GHAS) license.
- `pull_request_target` is **not recommended**: processing pull request code with a highly privileged token is an unnecessary risk.

### 10.2. `action.yml` (Composite Action)

- The action is a composite action (`action.yml` + `scripts/install.sh`) that downloads a **prebuilt** release binary: it downloads the archive for the runner's OS/architecture from GitHub Releases, verifies its SHA-256 and runs `blastree github`.
- Archive names contain no version: `blastree-<target>.tar.gz` and `blastree-<target>.tar.gz.sha256` (`sha256sum` format), so `releases/latest/download/...` works too. The archive contains only `blastree` (`blastree.exe`).
- Version selection: the `version` input; if empty, the tag the action is used with when it is a `vX.Y.Z` tag (`github.action_ref`), otherwise (`@main`, `@v1`) the latest release. The archive is downloaded without authentication from the repository the action comes from (`github.action_repository`; when the action is used as `uses: ./` this is empty and `GITHUB_REPOSITORY` is used). The download therefore works only from a public action repository; private repositories must use the `binary` input.
- The `binary` input skips the download and uses the given binary (built from source; Blastree's own live test workflow on its pull requests, `.github/workflows/blastree.yml`, uses it).
- `tar` is called with relative paths: Git Bash's `tar` on Windows mistakes paths such as `D:\...` for remote hosts.
- **Release workflow** (`.github/workflows/release.yml`): runs when a `v*.*.*` tag is pushed. It first checks that the tag matches the `blastree-cli` version, builds the five targets (musl targets with `musl-tools` and `CC_<target>=musl-gcc`; `aarch64` Linux natively on the `ubuntu-24.04-arm` runner; both macOS targets on `macos-latest`) and publishes the archives and checksums with `gh release create --verify-tag`. Release profile: `lto = "thin"`, `codegen-units = 1`, `strip = true`.
- A Dockerfile-based action is not used: `image: Dockerfile` means a Rust build (minutes) on every run and works only on Linux runners.
- Release binaries: `x86_64-unknown-linux-musl`, `aarch64-unknown-linux-musl`, `aarch64-apple-darwin`, `x86_64-apple-darwin`, `x86_64-pc-windows-msvc`.
- **Inputs:** `github-token` (default `github.token`), `fail-on-breaking`, `max-risk-score`, `max-blast-depth`, `enable-annotations`, `enable-comment`, `sarif-output`, `config`, `version`, `binary`.
- **Outputs:** `risk-score`, `risk-band`, `breaking-count`, `report-json`. `blastree github` writes them to `$GITHUB_OUTPUT`; the action has the JSON report written to `$RUNNER_TEMP/blastree-report.json`.

### 10.3. Revisions

- On a `pull_request` event, `actions/checkout` checks out the pull request's **merge commit** (`GITHUB_SHA` = the merge commit). The head SHA is therefore taken from the event file (`pull_request.head.sha`), the base SHA from `pull_request.base.sha`.
- The analysis covers `merge-base(base.sha, head.sha)..head.sha`. Even if the base branch moves on after the pull request is opened, those changes do not appear "reverted" in the pull request.
- The check run and annotations are attached to the **head SHA**; line numbers belong to the head files.
- The report shows revisions by branch name (`requested: "main"`, `"feature"`); SHAs stay in the `sha` field. Source links are based on `$GITHUB_SERVER_URL/{owner}/{repo}/blob/{head_sha}/` (correct for GitHub Enterprise Server too). The API address is read from `$GITHUB_API_URL`.
- If the event has no `pull_request` (e.g. `push`), the command fails with exit code 2. If the head SHA is not available locally, the error message includes a `fetch-depth: 0` hint.

### 10.4. Idempotent Pull Request Comment

- The first line of the comment is a hidden marker: `<!-- blastree:report -->`.
- Pull request comments are listed page by page (`per_page=100`, until a page has fewer than 100 results); the first comment whose body **starts** with the marker and whose author is the token's identity is updated with `PATCH`; otherwise one is created with `POST`. The token's identity comes from `GET /user`; the `GITHUB_TOKEN` of Actions is an app token, so this call returns 401/403 and the author is taken to be `github-actions[bot]`. The author and "starts with" checks keep a user comment that contains or quotes the marker from being overwritten.
- A GitHub comment body is limited to 65,536 characters. If the report exceeds `report.max_comment_chars`, sections are trimmed in reverse priority order (cosmetic details → structural details → possibly affected) and a note says the full report is in the job summary.

**Comment structure:**
1. **Top summary:** the risk score and band (`62/100 — Medium Risk`), the noise ratio (`79% of the 480 changed lines are cosmetic or moves`), the counts per category.
2. **Review-first list:** only `BreakingApi` and `Behavioral` changes; each with a `https://github.com/{owner}/{repo}/blob/{head_sha}/{path}#L{a}-L{b}` link.
3. **Blast radius table:** changed symbol | definitely affected | possibly affected | entry points | affected tests | example call chain.
4. **Dangling references:** locations that still use deleted/moved symbols.
5. **Collapsible details (`<details>`):** the risk score breakdown, moves (`Moved`, `CrossFileMoved`), structural changes, the cosmetic summary (listed one by one if `report.show_cosmetic = true`), possibly affected symbols, files outside the AST, warnings.

- The review-first list is sorted `BreakingApi` first, then by the number of definite callers, and has at most 50 lines; the rest are given as a count.
- Symbol names and call chains are written as inline code (so names such as `<module>` are not taken for HTML); `|` is escaped in table cells.
- Links are produced only when a link base is given (phase 5, `github` mode); in the CLI, locations are plain text. Deleted symbols are shown as `(deleted)` without a link.
- Trimming order: cosmetic → structural (including moves) → possibly affected. If the limit is still exceeded, the text is cut at a line boundary. Either way a trimming note is appended.

### 10.5. Check Run, Annotation and SARIF Mapping Table

The draft contradicted itself between §5.3 and §7.3 (one says every `Behavioral` change gets an annotation, the other only those with ≥3 callers). The single binding table:

| Case | Check annotation | SARIF `level` | SARIF `ruleId` |
| :--- | :--- | :--- | :--- |
| `BreakingApi` | `failure` | `error` | `BLAST001` breaking-api |
| Dangling reference (at the reference location in head) | `failure` | `error` | `BLAST002` dangling-reference |
| `Behavioral` and (≥3 definite callers **or** the changed symbol, or a symbol in its blast radius, is an entry point) | `warning` | `warning` | `BLAST003` high-impact-behavior |
| Other `Behavioral` (including `CrossFileMovedAndUpdated` / `MovedAndUpdated`) | `notice` | `note` | `BLAST004` behavior-change |
| `Structural`, `Cosmetic` | — | — | — |

- **Location:** the annotation is placed on the change's first evidence line (`new_line`), or on `new_span` if there is no evidence; the message includes the summary and the call chain. Changes with no counterpart in head (e.g. a deletion with no references left) get no annotation and appear only in the comment.
- **Check run:** created on the head SHA with the name `Blastree` and `status: completed`. `conclusion`: `failure` if a gate fired, `neutral` if there is a `BreakingApi` but the gates are off, `success` otherwise. `output.title`: `Risk 68/100 (medium): 1 breaking, 2 behavioral`; `output.summary`: the Markdown report (at most 65,535 characters, with the trimming rules of §10.4).
- **Annotation fields:** `path`, `start_line`, `end_line`, `annotation_level`, `title` (`BLAST001 Breaking API change`), `message` (the same as the SARIF message). The payloads are produced in `blastree-report` (`annotations`, `workflow_commands`).
- **Batching:** GitHub accepts at most 50 annotations per request. The first 50 go in the create request, the rest in `PATCH` requests of 50 (with the same title and summary; annotations accumulate). The overall cap is 1000, chosen by severity (failure → warning → notice, then path/line).

### 10.6. Fork Pull Requests and Tokens Without Permission

On pull requests from forks, `GITHUB_TOKEN` is read-only; comment and check run requests return 403.

- The Markdown report is **always** appended to `$GITHUB_STEP_SUMMARY` (with or without permission; the full report on the job page).
- If `head.repo` ≠ `base.repo` (or the head repository was deleted), nothing is written to the API and a `::notice` explains why. The same path is taken when the token environment variable (`--token-env`, default `GITHUB_TOKEN`) is empty (`::warning`).
- If the comment or check run request fails for any reason (401/403/404 with a permissions hint, other errors as they are), a `::warning` is printed; the job does not fail. The exit code depends only on the gates.
- If the check run could not be created, annotations are printed as workflow commands: `::error file=<path>,line=<n>,endLine=<m>,title=<title>::<message>` (`warning` and `notice` in the same form). Because of GitHub's per-step limits, at most 10 commands of each level are printed, by severity; the rest are counted in a single `::notice`. Values are escaped by GitHub's rules (`%`, `\r`, `\n`; in properties also `:` and `,`).

### 10.7. SARIF 2.1.0

- `version: "2.1.0"`, `$schema: "https://json.schemastore.org/sarif-2.1.0.json"`, and in `runs[0].tool.driver`: `name: "Blastree"`, `version`, `semanticVersion` and the four rules of §10.5 (`rules`: `id`, `name`, `shortDescription`, `fullDescription`, `defaultConfiguration.level`). `informationUri` is not written until the project has a public address (the field is optional).
- Each result: `ruleId`, `ruleIndex`, `level`, `message.text`, `locations[].physicalLocation` (`artifactLocation.uri` relative to the repository root and percent-encoded, `uriBaseId: "%SRCROOT%"`; `region.startLine/endLine`), `partialFingerprints: { "blastree/v1": ... }`, `properties: { category, action, symbol }` (only `symbol` for dangling references).
- Fingerprints contain no line numbers: `change.id` for changes; `<owning change.id or base symbol>:<path>:<ordinal in the file>` for dangling references.
- Results are written in (severity, path, line, rule, fingerprint) order. Message: the change summary, the details of breaking evidence if any, and an impact sentence ("Affects 3 definite and 1 possible callers, e.g. a <- b <- c."). The example chain is the first chain that reaches a route/main/job entry point, else one that reaches any entry point, else the deepest definite chain, else the first possible chain.
- Fields with timestamps (`invocations` etc.) are not written (determinism).
- Tests validate the output against the official SARIF 2.1.0 JSON schema: `tests/fixtures/sarif/sarif-schema-2.1.0.json` (the OASIS `sarif-spec` repository, errata01), with the `jsonschema` crate and no network access.

### 10.8. Browser Extension and Compliance (Phase 6)

The extension is for **personal use**: it is not published on the Chrome Web Store and is installed through `chrome://extensions` → Developer mode → "Load unpacked". The rules below are based on the texts as read on 4 December 2026 and are mandatory. Since the texts may change, they are read again before any change to the extension.

**Sources read**

- Google Terms of Service (`policies.google.com/terms`) and the Chrome Additional Terms of Service (`google.com/chrome/terms`). No clause forbids installing an unpacked extension, using developer mode, or personally changing how a page looks. What is forbidden: modifying Google's own software, circumventing protective measures, malware.
- Chrome extension documentation: the "Load unpacked" tutorial, remote-hosted code, `content_security_policy`, and the content script pages.
- Chrome Web Store Developer Program Policies. Although we do not publish, they are applied as a measure of good practice: a single purpose, the narrowest permissions, only the necessary data, no deceptive behavior, readable (not obfuscated) code.
- GitHub Terms of Service. §C requires compliance with the Acceptable Use Policies. §G.1 forbids copying or reusing GitHub's HTML/CSS/JavaScript and visual design. §H (API Terms): excessive request rates can lead to suspended access; rate limits may not be circumvented by sharing tokens.
- GitHub Acceptable Use Policies. §4: excessive automated bulk activity and undue load on servers are forbidden. §7: scraping is extracting information with a bot or browser; collecting through the API does not count as scraping. §9: excessive use of the service.
- GitHub REST API documentation: rate limits, best practices, the contents and pull request files endpoints, personal access tokens.

**Architectural decisions (derived from the rules)**

1. **The GitHub page is not modified; Chrome's side panel (`chrome.sidePanel`) is used.** The original spec's idea of "adding a tab to the pull request page" was dropped.
   - There are no content scripts; GitHub's DOM is not touched.
   - GitHub's HTML/CSS/JS or visual design is not copied (§G.1). The panel's style is the extension's own CSS.
   - The WASM file is not exposed to scripts on github.com through `web_accessible_resources`.
   - The risk of breaking whenever GitHub's interface changes disappears as well.
2. **Data comes only from the REST API.** github.com HTML is never read for data (AUP §7, scraping). Only `owner/repo/pull/N` is parsed from the tab's address.
3. **There is no remote code.** All JavaScript and `.wasm` files are inside the extension package. No code is downloaded or run from any address at run time. `eval` and `new Function` are not used.
4. **CSP:** `script-src 'self' 'wasm-unsafe-eval'; object-src 'self';` is written out explicitly for `extension_pages`. This is the narrowest policy Chrome allows; there is no `unsafe-eval`. WASM runs only in the side panel page.
5. **The narrowest permissions.**
   - `permissions`: only `sidePanel` and `storage`.
   - `host_permissions`: only `https://github.com/*` (to read the active tab's address) and `https://api.github.com/*`.
   - `tabs`, `<all_urls>`, `webRequest`, `scripting` and `cookies` are not requested.
6. **The only network destination is `api.github.com`.** There is no analytics, telemetry, error reporting or other server. Source code, analysis results and the token are sent nowhere. The browser's cookies are not used (`credentials: "omit"`).
7. **The user starts the analysis.** It runs once when the "Analyze" button in the panel is pressed.
   - There are no automatic requests on page load, timers, polling or background scans (AUP §4, §9).
   - When pressed again for the same pull request, only the pull request itself is read (1 request). If the head SHA has not changed, the files are not fetched again and the previous report is shown.
8. **Requests are serial and budgeted.**
   - Requests are sent one at a time, never concurrently (GitHub's best practices page).
   - Before an analysis, the remaining quota is read with `GET /rate_limit` (which does not count against the primary limit). If the required number of requests plus a margin exceeds the quota, the analysis does not start and the user is shown the reset time.
   - The number of requests is at most `2 + ⌈files/100⌉ + 2 × (AST files)`: the pull request, the merge-base, the paginated file list, and both versions of each file.
   - Files not eligible for the AST (the §6.1 policy) are not downloaded.
   - At most 50 files are analyzed by default; the settings allow up to 200. The rest are listed in the report as "not analyzed".
9. **Respecting rate limits:**
   - On a 403/429 response with `x-ratelimit-remaining: 0`, no request is sent until `x-ratelimit-reset`.
   - If `retry-after` is present, that long is waited.
   - There are no automatic retries; the analysis stops and the user is shown when they can try again.
   - A 404 response (a private repository, a token without access) is reported as "no access" and not retried.
10. **Cache:** file contents are kept in memory under the key `(owner, repo, sha, path)`. Since the content at a SHA never changes, the cache never goes stale. The cache is cleared when the panel closes.
11. **The token is optional.**
    - Without a token, only public repositories and 60 requests per hour are available.
    - For private repositories the user enters their own **fine-grained**, read-only, expiring token: selected repositories only, "Contents: Read" and "Pull requests: Read".
    - The token is kept in `chrome.storage.local` (not synced) and sent only to `api.github.com`, in the `Authorization: Bearer` header.
    - The token is never logged or shown on screen.
    - The settings page states plainly that `chrome.storage.local` is not encrypted; there is a button to delete the token.
    - The token is not shared with anyone (ToS §H).
12. **Safe display:** no text from the API or the analysis is put on the page with `innerHTML`; only `textContent` and DOM APIs are used.
13. **Readable code:** the extension's JS is neither minified nor obfuscated. The glue file generated by `wasm-bindgen` goes into the package as is.
14. **Scope:** the blast radius and risk score are not in the extension, because they would require fetching the whole repository, which runs into the excessive use limits of §4 and §9. The extension shows only the semantic diff: category, action, evidence lines, moves, noise ratio. The Action is used for the blast radius.
15. **Publishing:** if the extension is ever published or distributed to others, this section is to be re-evaluated. A privacy policy would then be required, and a GitHub App/OAuth is recommended instead of a personal token.

---

## 11. Determinism, Performance and Security

### 11.1. Determinism Rules (mandatory)

1. There are no time-based limits; only byte and node count limits.
2. Nothing that reaches the output depends on `HashMap`/`HashSet` iteration order; outputs are always sorted: changes by (path, line, qualified name, id); affected symbols by (hop, confidence descending, path, name).
3. `rayon` results are collected with the order-preserving `par_iter().map(..).collect::<Vec<_>>()`; merge steps are sequential.
4. Every greedy choice has a defined tie-breaker (path, line, pre-order index).
5. The risk score and percentages are computed with integer arithmetic.
6. Paths are relative to the repository root and use `/` separators (Windows included).
7. Outputs contain no timestamps, absolute paths or machine names.
8. In CI the same fixtures run on Linux and Windows; the JSON outputs are compared byte for byte.

### 11.2. Performance

- Target: parse + diff + call graph in **< 2 seconds** in total for a synthetic 500-file repository on `ubuntu-latest` (4 vCPU).
- Unchanged files are parsed once; changed files twice (base + head).
- Large and generated files are outside the analysis per §6.1 (DoS/OOM protection).

### 11.3. Security

- **No code is executed:** files are only parsed; no script, hook or configuration in the analyzed repository is run.
- **Zero code leakage:** the whole analysis runs locally on the user's runner; source code is never sent to a third-party server or an LLM API. The only network traffic is to the GitHub API in `github` mode.
- The token is never logged: it is sent only in the `Authorization: Bearer` header; error messages consist of the method, path, HTTP status and the API's `message` field (tests check that the token does not appear on stdout/stderr). `tracing` is not used.
- git is called with fixed, safe flags (`-c core.quotepath=off`, `-z` NUL-separated output, `--no-ext-diff --no-textconv` to disable the user's `diff.external`/`textconv` settings).

### 11.4. Code Quality Gates

Mandatory CI rules for the whole repository (Linux + Windows): `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`. Optional: `cargo deny check` (license and security audit).

---

## 12. Testing and Verification Strategy

1. **Unit tests:** role classification, export detection, signature extraction, reference extraction and canonicalization for every `LanguageAdapter`. Equivalence tests go **both ways**:
   - *Must be equal:* `'a'` = `"a"`, `0xFF` = `255`, `1_000` = `1000`, `x => x` = `(x) => x`, `{'a': 1}` = `{a: 1}`, `(a * b) + c` = `a * b + c`, trailing comma and comment differences.
   - *Must differ:* Python `1` ≠ `1.0`, `b'x'` ≠ `'x'`, `(a?.b).c` ≠ `a?.b.c`, `(a + b) * c` ≠ `a + b * c`, `"1"` ≠ `1`.
2. **Golden snapshot tests (`insta`):** every scenario is kept under `tests/fixtures/` as base/head file pairs or small repositories; the JSON, Markdown and SARIF outputs are checked with snapshots. Required scenarios:
   - A move within a file → `Moved`; a mere line shift → **no** change
   - A move to another file → `CrossFileMoved` (`Structural`)
   - An exported symbol moved, old imports left behind → `BreakingApi` + dangling references
   - Logic changed during a move → `CrossFileMovedAndUpdated` (`Behavioral`)
   - Only local renames during a move → `CrossFileMovedAndUpdated` (`Structural`)
   - An optional parameter at the end → not breaking; adding a required parameter → `BreakingApi`
   - A Python parameter renamed → `BreakingApi`; a TS parameter renamed → `Structural`
   - A condition inverted → `Behavioral` + `ConditionChanged` evidence
   - A docstring change → `Cosmetic`; import order → `Cosmetic`
   - A file run through Prettier, Black or gofmt (also `gofmt -s`) → entirely `Cosmetic`
   - A dynamic call → `Heuristic`; an import through a barrel → `SameModule`; JSX usage → an edge
3. **Formatter corpus:** the cosmetic detection rate is measured on real Prettier, Black and gofmt output (generated offline and committed); the target is 100%.
   - `tests/fixtures/formatters/src` holds ten hand-written TS, TSX, JS, Python and Go files in a messy style. Each is run through Prettier, Black or gofmt with two option sets; for gofmt, which has no style options, they are plain `gofmt` and `gofmt -s` (`scripts/format-corpus.mjs`; tool versions and options in that folder's README).
   - `crates/blastree-diff/tests/formatters.rs` diffs every pair of versions (30 pairs): every change must be `Cosmetic`, and no line may count as semantic.
   - Its first run found 27 false findings. They led to the rules for `{" "}` in JSX, `new Foo`, stray `;`, leading `|`/`&`, `class A():` (§6.2e), and to comparing signature types by hash (§6.8). The rate is now 100%.
   - The Go files' first run found 22 false findings: plain gofmt drops the parentheses of a lone result type (`func f() (int)`), and `gofmt -s` rewrites composite literals, `len` slice ends and blank `range` variables. That led to the Go rules at the end of §6.2e, and to the `UnwrapField` treatment. Number prefixes, import order, semicolons and alignment were already equivalent.
4. **Determinism test:** the same analysis runs twice, and on Linux and Windows; the outputs must be byte-for-byte equal. The end-to-end tests (`crates/blastree-cli/tests/analyze.rs`) set up real git repositories under `CARGO_TARGET_TMPDIR`: base is committed to `main`, head to `feature`; author, date and git configuration are fixed (`GIT_CONFIG_GLOBAL`, `GIT_CONFIG_NOSYSTEM`), so commit SHAs and snapshots are the same on every machine. Files are written anew rather than with `fs::copy`: on Windows a copy keeps the source file's modification time, and a same-sized change then looks unchanged to the git index.
5. **Schema validation:** the SARIF output is validated against the official 2.1.0 schema, the JSON output against the `schema_version: 1` contract.
6. **Real pull request regression set:** at least 10 real refactoring/bug fix pull requests from open source TypeScript and Python repositories (and Go, since Phase 7); the false positive rate is measured. Target: a `BreakingApi` false positive rate < 5%.
   - `scripts/regression.mjs` runs 12 ordinary pull requests and 4 intentional breaks from 8 projects (ky, zustand, commander.js, axios, httpx, requests, click, attrs). The verdicts are in [`regression.md`](regression.md); the script needs network access, so it does not run in CI.
   - The first run gave 8 `BreakingApi` findings on the ordinary pull requests, all false positives: exports of internal modules. That led to the package API rule (§6.7).
   - Final run: 5 findings over the 16 pull requests, all correct (0% false positives), and every intentional break is caught.
   - Go (Phase 7b): 15 ordinary pull requests and 4 intentional breaks from 7 projects (chi, cobra, gin, zap, echo, testify, logrus). The ordinary ones give no `BreakingApi` finding; an exported function deleted under `internal/` is demoted by the package API rule. The 4 breaks give 11 findings, all correct. The whole set is now 35 pull requests from 15 projects, with 0% false positives.
   - TS type reference edges (Phase 8): the rerun gives the same findings. One risk score changes: zustand `943af08` goes from 41 to 49, because `devtools` and its module now use the changed `StoreApiWithDevtools` type.
   - Python and Go type reference edges (Phase 9): the rerun gives the same findings. One risk score changes: logrus `897f3dd` goes from 25 to 21, because a test in `logrus_test.go` takes the renamed `FieldLogger` as a parameter type, so the seed is now covered by a test (§7.7).
   - Monorepo check (Phase 10, not part of the set): five TanStack Query commits (a pnpm workspace of 27 library packages plus examples and integrations) give the same findings with and without workspace resolution, and no new unresolved import. The blast radius now crosses packages: a change to `hydrate` in `query-core` reaches 296 definite users instead of 3, in the React, Preact, Vue, Solid and Lit packages and the examples.
7. **Performance benchmark (`criterion`):** synthetic repositories of 100 and 500 files; the target is in §11.2.
   - `crates/blastree-engine/benches/analyze.rs` (`cargo bench -p blastree-engine`) generates the repositories in memory: ¾ TypeScript and ¼ Python, each file importing from three earlier modules, with eight functions and a class. 5% of the files change (an operator and an added statement). It runs the whole `blastree analyze` pipeline except git: parsing the unchanged files, then parse, diff, call graph, blast radius and risk.
   - First measurement (Intel i7-11800H, Windows): 500 files in 130 ms with all 16 threads, 0.31 s with 4 threads (`RAYON_NUM_THREADS=4`, close to the runner's 4 vCPU); 100 files in 31 ms / 56 ms.
   - For comparison, real pull requests end to end, git included: 0.5–0.7 s (ky, 97 source files; axios, 284; httpx, 60).

---

## 13. Phased Implementation Plan (Milestones and Acceptance Criteria)

The phases are implemented in order; each phase is committed once its acceptance criteria are verified and the tests pass.

### Phase 0 — Workspace Skeleton and Quality Infrastructure
- **Work:** a Cargo workspace (edition 2024, resolver 3), six crates (`blastree-ast`, `blastree-diff`, `blastree-graph`, `blastree-git`, `blastree-report`, `blastree-cli`), `rust-toolchain.toml`, `rustfmt`/`clippy` settings, `.gitattributes`, a Linux + Windows CI workflow.
- **Acceptance criteria:** `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace` pass; `blastree --version` works.

### Phase 1 — `blastree-ast`: IR, Canonicalization and the TS/JS/Python Adapters
- **Work:** the types of §5.1–5.4; the file policy (§6.1); IR construction and the `NodeTreatment` rules (§6.2); the Merkle hash (§6.3); the TS/TSX/JS and Python adapters (extraction of definitions, exports, signatures, references and docstrings).
- **Acceptance criteria:** every row of the equal/differ tables in §12.1 passes; files containing the same function with different indentation, quotes, trailing commas, comments and parentheses produce the same `subtree_hash`; reference extraction catches the JSX, `new`, decorator, callback and `extends` forms.

### Phase 2 — `blastree-diff`: Matching, Actions, Aggregation, Classification
- **Work:** four-phase matching (§6.4), node actions (§6.5), symbol aggregation (§6.6), classification and signature compatibility (§6.7–6.8), line attribution (§6.9).
- **Acceptance criteria:** the diff scenarios of §12.2 pass as `insta` snapshot tests (except those that need dangling references; they belong to phase 3). Scenarios are kept under `tests/fixtures/diff/<scenario>/{base,head}/`; files are paired by relative path, the tests are in `crates/blastree-diff/tests/scenarios.rs`, and every scenario runs twice for determinism.

### Phase 3 — `blastree-graph`: Call Graph, Blast Radius, Risk
- **Work:** module resolution (§7.2), edge resolution and confidence (§7.3), ghost nodes and dangling references (§7.4), reverse BFS (§7.5), entry point/test detection (§7.6), the risk score (§7.7).
- **Acceptance criteria:** in an A → B → C chain linked by explicit imports, `Exact` confidence, `SameModule` through a barrel and `Heuristic` for a dynamic call propagate correctly, and the two groups are listed separately; the old imports of a moved export are found as dangling references; the example in §7.7 produces exactly 62 points. Scenarios are kept under `tests/fixtures/graph/<scenario>/{common,base,head}/` (`common` exists on both sides; `base`/`head` add or overwrite files on one side; non-source files become `project_files`); the tests are in `crates/blastree-graph/tests/scenarios.rs` and snapshot the edge list, entry points, promoted changes, blast radii and the risk breakdown. The §7.7 example is a `risk_score` unit test.

### Phase 4 — `blastree-git`, `blastree-report` and `blastree-cli` Integration
- **Work:** the git CLI backend (merge-base, rename detection, reading contents, working tree mode), the Terminal/JSON/Markdown/SARIF reporters, `.blastree.toml`, the `analyze` and `diff` commands, exit codes.
- **Acceptance criteria:** `blastree analyze --base main --head HEAD --format sarif` produces SARIF 2.1.0 that conforms to the official schema; `--format markdown` prints a readable summary on a real Git repository; the determinism test (§12.4) passes.
- **Notes:** the orchestration (file policy, parallel parsing, diff, graph, statistics) moved in phase 6 from `blastree-cli/src/pipeline.rs` to the `blastree-engine` crate; the CLI only turns the git snapshot into engine input; `blastree-report` holds only the model and pure rendering. `blastree-git` calls git with fixed flags (`-c core.quotepath=off -c core.autocrlf=false`, `--no-ext-diff --no-textconv --no-color`, `GIT_TERMINAL_PROMPT=0`, `GIT_OPTIONAL_LOCKS=0`); it reads file contents with `cat-file --batch`, uses `check-attr --stdin` for `.gitattributes`, counts `C` records from copy detection as added files and skips symbolic links. The end-to-end tests run the graph scenarios (§13 phase 3) on real repositories and snapshot the terminal/JSON/Markdown/SARIF outputs; gates, invalid configuration, `analysis.exclude`, working tree mode (including untracked files) and the `diff` command are tested separately. GitHub links (`link_base`) and annotation payloads belong to phase 5.

### Phase 5 — GitHub Action, Check Run Annotations and Live Test
- **Work:** the `blastree github` mode (idempotent comment, check run + annotation batches of 50, fork fallback), the release workflow (multi-platform binaries + SHA-256), the composite `action.yml`.
- **Acceptance criteria:** on a pull request opened in a test repository the Action triggers automatically; on a new push the comment is updated (no new comment is created); `BreakingApi` and high-impact lines appear as inline annotations on the *Files Changed* screen; on a fork pull request the report lands in the job summary.
- **Notes:** the GitHub API client runs synchronously with `ureq` (`blastree-cli/src/github/`). The end-to-end tests (`crates/blastree-cli/tests/github.rs`) run `blastree github` on real git repositories against a fake GitHub API on localhost: creating a comment and updating its own comment (a quote and another user's comment are skipped), the check run body and `conclusion`, 60 annotations split into 50 + 10, the fork and 403 fallbacks, behavior without a token, `$GITHUB_OUTPUT` and the step summary. `scripts/install.sh` is tried against a local fake release at a `file://` address (`BLASTREE_RELEASE_URL`). The live acceptance test is done with `.github/workflows/blastree.yml` once the repository is pushed to GitHub and a pull request is opened; the release workflow is verified on the first `v*` tag.

### Phase 6 (Optional) — WASM and Browser Extension
- **Work:** first, a technical spike on compiling tree-sitter to the `wasm32` target; then `blastree-wasm` and a Manifest V3 extension that shows a pull request's semantic diff in Chrome's side panel (§10.8).
- **Acceptance criteria:** the extension classifies and shows pull request changes with the local WASM engine, without sending requests to any server but `api.github.com` and without modifying the GitHub page; the rules of §10.8 (permissions, CSP, serial and budgeted requests, rate limit behavior) are verified by tests or by inspecting the manifest.
- **Notes:**
  - **Build:** `node scripts/build-extension.mjs` first builds `blastree-wasm` for `wasm32-unknown-unknown`, then writes it to `extension/wasm/` with `wasm-bindgen --target web`. That folder is generated and not committed. Requirements: clang (on Windows the LLVM package; the script finds it under `C:/Program Files/LLVM/bin`) and a `wasm-bindgen-cli` of the same version as in `Cargo.lock`. Since `strip = true` would also delete the `target_features` section that wasm-bindgen reads, the script overrides the release profile with `strip = "debuginfo"`.
  - **WASM interface:** `analyze(json)` takes an `AnalyzeRequest`: both revisions, and for every changed file the paths and either the contents or `omitted: "not_analyzable" | "limit"` with the API's line counts. The return value is a report in the same schema as `blastree analyze --format json`; with no call graph, `blast_radius` and `dangling` are empty. Files that were not fetched are still listed in the report: unsupported ones as `unsupported_language`, those over the limit as `excluded`.
  - **Extension files:** `github.js` is the API client: a serial request queue, `credentials: "omit"`, rate limit errors. `pull.js` loads the pull request, the merge-base (the `compare` endpoint), the paginated file list and the contents; it checks the budget and caches by SHA. `render.js` draws the report with DOM APIs and `textContent` only. The others: `sidepanel.*`, `options.*`, `background.js` (only `setPanelBehavior`).
  - **Tests:** `extension/test/` runs with `node --test`, without dependencies.
    - API client: serial order, requests without cookies, the token header, no retries on rate limits, 404.
    - Loader: merge-base and head contents, the file limit, budget refusal, the cache.
    - Rendering helpers.
    - Compliance: manifest permissions and CSP; no `innerHTML`, `eval`, dynamic `import` or timers; only `github.com` and `api.github.com` addresses; `fetch` only in `github.js`.
    - End to end: a pull request loaded from a fake API is analyzed with the real WASM module.
    - `test/panel-harness.html` is a development tool that runs the side panel in an ordinary page with a fake API and a fake `chrome` object.
  - **CI:** the `extension` job in CI builds the WASM on Ubuntu and runs the tests.

### Phase 7 — Go
- **Work:** Go as the fourth language, in two steps. 7a: the grammar, the adapter (canonicalization, definitions, references, signatures, entry point hints), the file policy and the diff rules (§6.1, §6.2, §6.4, §6.7, §6.8, §8). 7b: the call graph (module resolution with `go.mod`, a package as a directory, `SameModule` edges, the package API rule for `internal/` directories), then a gofmt corpus and Go pull requests in the regression set.
- **Acceptance criteria:** gofmt-only changes are `Cosmetic`; the Go API rules of §6.7 and §6.8 are covered by tests; the browser extension's WASM still builds; in 7b, callers in other packages are found through imports.
- **Status:** 7a is done. `tree-sitter-go` is pure C with no external scanner, and the WASM module builds with it. Tests: Go cases in `blastree-ast/tests/equivalence.rs` and `extraction.rs`, the diff scenario `go_api`, and Go signature rules in `signature.rs`. The call graph of 7b is done: the graph scenario `go_module` covers imports between packages, calls between the files of a package, receivers, an external test package, build variants, a dot import, a deleted exported function still called from another package, the `internal/` rule and the module root's public API; the `go.mod` parser is a unit test in `resolve.rs`. The gofmt corpus (§12.3) and the Go pull requests of the regression set (§12.6) are done too, so Phase 7 is complete.

### Phase 8 — TypeScript Type Reference Edges
- **Work:** type names in TS type positions become `TypeRef` references (§5.2) and graph edges (§7.1, §7.3), so the users of a changed exported interface or type enter its blast radius.
- **Acceptance criteria:** direct, qualified (`ns.Order`) and generic-argument uses produce `Exact` edges; type parameters, mapped and inferred names that shadow a real type produce none; a deleted type still used in head gives a dangling reference at each use; the regression set keeps 0% false positives.
- **Status:** done. Tests: `typescript_type_references` in `extraction.rs` and the graph scenario `ts_type_refs` (an interface losing a member, with users at hop 1 and 2, a test file, `implements Repo<Order>`, a namespace-qualified use, a deleted type alias still used, and shadowing type parameters). The regression set gives the same findings; only one risk score changes (§12.6).

### Phase 9 — Python and Go Type Reference Edges
- **Work:** names in Python annotations and Go type positions become `TypeRef` references (§5.2, §7.3), as TypeScript types did in Phase 8.
- **Acceptance criteria:** direct, qualified (`models.Order`) and nested uses (`list[Order]`, `map[string]Order`) produce edges, as do Python forward references; PEP 695 and Go type parameters that shadow a real type produce none, Go generic receivers included; a deleted type still used in head gives a dangling reference at each use; the regression set keeps 0% false positives.
- **Status:** done. Tests: `python_type_references` and `go_type_references` in `extraction.rs`, and the graph scenarios `py_type_refs` and `go_type_refs` (a class or struct losing a field, with users at hop 1 and 2, a test file, a qualified use, a forward reference or a same-package method, a deleted type still used, and shadowing type parameters). The regression set gives the same findings; only one risk score changes (§12.6).

### Phase 10 — Monorepo Workspaces
- **Work:** TS/JS imports of workspace packages (`package.json` `workspaces`, `pnpm-workspace.yaml`) resolve to the packages' source files, and each file uses the nearest tsconfig (§7.2), so a change in one package reaches its users in the others.
- **Acceptance criteria:** a package name and its subpaths resolve through `exports` (exact keys, `*` patterns, conditions), the entry fields or the source layout, with build outputs and declaration files mapped back to sources; workspace globs with `!` exclusions are honored; a nested tsconfig's `paths` win over the root's; a name that only shares a prefix with a package (`@acme/core-extra`) stays external; the regression set keeps the same findings.
- **Status:** done. Tests: the resolver unit tests `npm_workspaces`, `pnpm_workspace_lists`, `workspace_package_entries`, `nearest_tsconfig_wins` and `package_file_maps_declarations_to_sources`, and the graph scenario `ts_workspaces` (a pnpm workspace whose shared package changes a signature and deletes an export, used from a UI package and an app with its own tsconfig `paths`, plus a fixture package excluded by a `!` pattern). The regression set gives the same findings; on TanStack Query the blast radius crosses packages (§12.6).

### Phase 11 — Rust
- **Work:** Rust as the fifth language, in two steps. 11a: the grammar, the adapter (canonicalization, attributes, definitions, references, signatures, entry point hints), the file policy and the diff rules (§6.1, §6.2, §6.4, §6.7, §6.8, §8). 11b: the call graph (module resolution with `mod`, `crate::`, `super::` and Cargo workspaces, the package API rule), then a rustfmt corpus and Rust pull requests in the regression set.
- **Acceptance criteria:** rustfmt-only changes are `Cosmetic`; the Rust API rules of §6.7 and §6.8 are covered by tests; adding or removing an item's first attribute keeps it one definition; the browser extension's WASM still builds; in 11b, callers in other modules and crates are found through `use` paths.
- **Status:** 11a is done. `tree-sitter-rust` has an external scanner in C, and the WASM module still builds with no unresolved C symbol. Tests: Rust cases in `blastree-ast/tests/equivalence.rs` (spellings, rustfmt-style reformatting, different meanings) and `extraction.rs` (definitions and exports, signatures, references, entry points), the literal unit test in `canon.rs`, and the diff scenario `rust_api` (struct fields and visibility, enum variants with and without `#[non_exhaustive]`, a removed derive, trait items, receivers, `async`, a removed re-export, an attribute added to an item, a local rename in a closure, and a rustfmt-only change).

### Final Step — English Pass
- This document was translated into English as `docs/SPEC.md` (`SPEC.tr.md` remains as the Turkish copy); the README was translated as well.

---

## Appendix A: Changes from the Draft Specification

**Errors corrected**

1. The comparison is `merge-base(base, head)..head` instead of `base..head` (§2, §10.3); in the Action the head SHA is taken from the event file.
2. Hash bag similarity instead of Dice for cross-file similarity; with the draft's definition the score was always 0 (§6.4 phase D).
3. Moving an exported symbol to another file is `BreakingApi` when old imports remain (§6.7).
4. A definition of exports for Python, and the rule that parameter names are API there (§6.7).
5. A signature compatibility table instead of "parameter count changed = BreakingApi" (§6.8).
6. The "atomic" node concept, since string/number literals are not leaves in tree-sitter (§6.2).
7. Number normalization preserves the type (Python int/float, JS BigInt) (§6.2).
8. Stripping parentheses needs no precedence analysis; the optional chaining exception (§6.2).
9. Python string prefixes (`b`, `r`, `f`) are preserved (§6.2).
10. A separate grammar for `.tsx`, `tree-sitter-javascript` for JS (§6.1).
11. The contradiction in the annotation rules was resolved in a single table (§10.5).
12. The category of a function changed during a move is `max(Structural, inner category)` (§6.7).
13. Global deduplication in the risk score, test files scoring nothing, a narrower definition of entry points, integer arithmetic and risk bands (§7.6, §7.7).
14. The time-based limit was removed (determinism) (§6.1, §11.1).
15. File scanning moved from `call-graph` to `blastree-git` (architecture rule) (§4.3, §7.1).
16. Integration tests moved to the crates' `tests/` folders; the root `tests/` was never compiled (§4.1).
17. A composite action that downloads a prebuilt binary instead of a Dockerfile-based action (§10.2).
18. A step summary + workflow command fallback for fork pull requests (§10.6).
19. A meaningful redefinition of `SameModule` for TS/Python (§7.3).

**Gaps filled**

20. Aggregation from node actions to the symbol level (§6.6).
21. The GumTree recovery phase and the same-kind constraint (§6.4 phase C).
22. LCS-based move detection; a line shift does not count as a move (§6.5).
23. The `Renamed` action and the local rename rules (§5.5, §6.7).
24. Phase order: pull-request-wide one-to-one matching before bottom-up (§6.4 phase B).
25. Module resolution (TS/JS and Python) (§7.2).
26. JSX, `new`, decorator, callback (value reference) and inheritance references (§5.2).
27. Qualified node identity and the `<module>` pseudo-node (§7.1).
28. Ghost nodes and dangling references (§7.4).
29. The guard against heuristic edge explosion (§7.3).
30. Concrete entry point and test file rules (§7.6).
31. Common TS definition forms and Python `decorated_definition` (§8).
32. Docstrings moved into the cosmetic channel (§6.2).
33. Tree-sitter parse errors, BOM, non-UTF-8 files (§6.1).
34. Additional Prettier/Black equivalences and the side-effect import exception (§6.2, §6.7).
35. Fixes to the IR data model (leaf `label`, `field`, `size`, `Span`; the `Whitespace` role removed) (§5.1).
36. An unambiguous hash encoding (length prefixes + type tag) (§6.3).
37. `treatment`, `canonical_kind`, `extract_definitions` and entry point methods on `LanguageAdapter` (§5.4).
38. A top-level `AnalysisReport`, `schema_version`, stable change ids and evidence lines (§5.5, §5.7, §6.6).
39. `.blastree.toml` configuration and the order of precedence (§9.3, §9.4).
40. The CLI command surface (§9.1); independent gates (§9.2).
41. The line attribution and noise ratio algorithm (§6.9).
42. Determinism rules (§11.1).
43. The pull request comment size limit, author check, annotation location and SARIF upload step (§10.4–10.7).
44. Additional exclusion rules (`linguist-generated`, `@generated`, more lock files) (§6.1).
45. The WASM build risk and the spike requirement (§4.2, phase 6).
46. Naming: `semantic-diff` → `blastree` (binary, crates, marker, action).

**Technology changes**

47. `git2` → the git CLI (behind a `GitBackend` trait); `octocrab + tokio` → `ureq`; `handlebars` → `std::fmt`; added: `tree-sitter-javascript`, `similar`, `globset`, `toml`, `insta`, `criterion` (§4.2).

## Appendix B: Left for Later Versions

- Treating template literals without substitutions as equivalent to strings.
- Python implicit string concatenation (`"a" "b"` = `"ab"`).
- Recognizing function ↔ method conversions (moving into a class) as moves.
- An incremental parse cache.
- More languages: Java.
- Go: receiver (`T` ↔ `*T`) and type parameter changes in signatures; exported package-level `var`/`const` as API; type inference for method calls on variables (`e := &Engine{}; e.Total()` is `Heuristic`); evaluating build constraints; `go.work` and `vendor/` directories.
