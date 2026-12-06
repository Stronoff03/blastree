//! Building the confidence-labelled call graph (SPEC §7.1–7.4, §7.6).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use blastree_ast::{
    EntryPointKind, ImportedName, MODULE_SYMBOL, ParsedFile, ReferenceKind, SemanticRole,
    SymbolReference,
};
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use serde_json::Value;

use crate::{
    index::{Binding, Chain, Entity, FileIndex, MAX_INDIRECTION, Resolver, Table, is_go_test},
    model::{
        DanglingGroup, Edge, EdgeConfidence, GraphError, GraphInput, GraphOptions, Location,
        SymbolKey,
    },
    resolve::{ModuleRef, ModuleResolver, dirname, join, load_go_modules, load_tsconfig, ts_file},
};

/// Common method names that would connect unrelated code (SPEC §7.3).
const STOPLIST: &[&str] = &[
    "get", "set", "has", "add", "delete", "clear", "map", "filter", "reduce", "forEach", "find",
    "some", "every", "includes", "push", "pop", "shift", "slice", "splice", "concat", "join",
    "split", "replace", "trim", "then", "catch", "finally", "toString", "valueOf", "keys",
    "values", "entries", "items", "append", "extend", "update", "copy", "format", "__init__",
    "__str__", "__repr__", "log", "error", "warn", "info", "debug", "emit", "on", "off",
];

const DEFAULT_TEST_PATTERNS: &[&str] = &[
    "**/*.test.{ts,tsx,js,jsx,mjs,cjs}",
    "**/*.spec.{ts,tsx,js,jsx,mjs,cjs}",
    "**/__tests__/**",
    "**/test_*.py",
    "**/*_test.py",
    "**/tests/**",
    "**/conftest.py",
    "**/*_test.go",
];

/// Build output directories whose sources usually live in `src/`.
const BUILD_DIRS: &[&str] = &["dist/", "distribution/", "lib/", "build/", "out/"];
/// Where `package_source` looks for the source of a build output path.
const SOURCE_DIRS: &[&str] = &["src/", "source/"];
/// Format folders inside a build directory (`dist/esm/index.js`).
const FORMAT_DIRS: &[&str] = &["esm/", "cjs/", "mjs/", "types/"];

#[derive(Debug, Clone)]
pub(crate) struct NodeInfo {
    pub key: SymbolKey,
    pub line: u32,
    pub is_test: bool,
    pub entry_point: Option<EntryPointKind>,
    /// Exists only in base (SPEC §7.4).
    pub ghost: bool,
}

/// The call graph of the head tree, with ghost nodes for removed symbols.
#[derive(Debug, Clone)]
pub struct CallGraph {
    pub(crate) nodes: Vec<NodeInfo>,
    pub(crate) index: HashMap<SymbolKey, usize>,
    /// Callers of each node, sorted by caller key.
    pub(crate) incoming: Vec<Vec<(usize, EdgeConfidence)>>,
    edges: Vec<(usize, usize, EdgeConfidence)>,
    pub(crate) dangling: BTreeMap<SymbolKey, Vec<Location>>,
    /// File -> symbols it imports directly.
    pub(crate) imports: BTreeMap<String, BTreeSet<SymbolKey>>,
    /// Package API (SPEC §7.6): every symbol a package entry exposes, even
    /// when the node already has another entry point kind.
    pub(crate) public_api: BTreeSet<SymbolKey>,
    /// Files whose every export is package API: entry files, and files they
    /// re-export with `export *`.
    pub(crate) public_files: BTreeSet<String>,
    /// Directories of `package.json` files with at least one entry found.
    pub(crate) package_roots: BTreeSet<String>,
    /// Go files nothing outside the repository can import: `package main`,
    /// and packages under an `internal` or `testdata` directory.
    pub(crate) go_private: BTreeSet<String>,
    /// Test file patterns, for paths that have no node (deleted symbols).
    tests: GlobSet,
    pub unresolved_dynamic_calls: u32,
    pub unresolved_imports: u32,
    pub warnings: Vec<String>,
}

impl CallGraph {
    /// Every edge, sorted by (from, to).
    pub fn edges(&self) -> Vec<Edge> {
        self.edges
            .iter()
            .map(|&(from, to, confidence)| Edge {
                from: self.nodes[from].key.clone(),
                to: self.nodes[to].key.clone(),
                confidence,
            })
            .collect()
    }

    /// Entry points, sorted by key.
    pub fn entry_points(&self) -> Vec<(SymbolKey, EntryPointKind)> {
        let mut out: Vec<_> = self
            .nodes
            .iter()
            .filter_map(|n| n.entry_point.map(|k| (n.key.clone(), k)))
            .collect();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    /// Head references to symbols that exist only in base, sorted by symbol.
    pub fn dangling(&self) -> Vec<DanglingGroup> {
        self.dangling
            .iter()
            .map(|(symbol, locations)| DanglingGroup {
                symbol: symbol.clone(),
                locations: locations.clone(),
            })
            .collect()
    }

    /// True for nodes of symbols that exist only in base (SPEC §7.4).
    pub fn is_ghost(&self, key: &SymbolKey) -> bool {
        self.index.get(key).is_some_and(|&i| self.nodes[i].ghost)
    }

    pub fn is_test_file(&self, key: &SymbolKey) -> bool {
        self.index.get(key).is_some_and(|&i| self.nodes[i].is_test)
    }

    /// Whether `path` matches the test file patterns (SPEC §7.6).
    pub fn is_test_path(&self, path: &str) -> bool {
        self.tests.is_match(path)
    }

    pub(crate) fn node(&self, key: &SymbolKey) -> Option<usize> {
        self.index.get(key).copied()
    }
}

/// What one file contributes to the graph.
#[derive(Default)]
struct FileOutcome {
    /// (from symbol, to, confidence).
    edges: Vec<(String, SymbolKey, EdgeConfidence)>,
    /// Base symbols this file still references.
    dangling: Vec<(SymbolKey, Location)>,
    imports: Vec<SymbolKey>,
    unresolved_dynamic: u32,
    unresolved_imports: u32,
}

/// Name -> candidate keys for heuristic matching, sorted.
struct Candidates {
    methods: HashMap<String, Vec<SymbolKey>>,
    top_level: HashMap<String, Vec<SymbolKey>>,
    stoplist: HashSet<String>,
    limit: usize,
}

struct Context<'t, 'a> {
    head: Resolver<'t, 'a>,
    base: Resolver<'t, 'a>,
    candidates: &'t Candidates,
}

/// Builds the call graph from in-memory files.
pub fn build_graph(
    input: &GraphInput<'_>,
    options: &GraphOptions,
) -> Result<CallGraph, GraphError> {
    let tests = glob_set(
        options
            .test_patterns
            .clone()
            .unwrap_or_else(|| {
                DEFAULT_TEST_PATTERNS
                    .iter()
                    .map(|p| p.to_string())
                    .collect()
            })
            .iter(),
    )?;
    let configured_files = glob_set(options.entry_points.files.iter())?;
    let mut warnings = Vec::new();

    let mut head_files: Vec<&ParsedFile> = input.head.to_vec();
    head_files.sort_by(|a, b| a.arena.file_path.cmp(&b.arena.file_path));
    head_files.dedup_by(|a, b| a.arena.file_path == b.arena.file_path);
    let head: BTreeMap<&str, FileIndex<'_>> = head_files
        .iter()
        .map(|f| (f.arena.file_path.as_str(), FileIndex::new(f)))
        .collect();
    let overlay: BTreeMap<&str, FileIndex<'_>> = input
        .base
        .iter()
        .map(|f| (f.arena.file_path.as_str(), FileIndex::new(f)))
        .collect();
    let mut dirs = HashSet::new();
    for path in head.keys().chain(overlay.keys()) {
        let mut dir = dirname(path);
        while !dir.is_empty() && dirs.insert(dir.to_string()) {
            dir = dirname(dir);
        }
    }
    let head_go = go_dirs(head.values());
    let all_go = go_dirs(head.values().chain(overlay.values()));
    let go_private = head
        .values()
        .chain(overlay.values())
        .filter(|f| f.is_go && is_go_private(f))
        .map(|f| f.path.to_string())
        .collect();

    let modules = ModuleResolver {
        ts: match &options.tsconfig {
            Some(path) => load_tsconfig(input.project_files, path, &mut warnings),
            None => load_tsconfig(input.project_files, "tsconfig.json", &mut warnings)
                .or_else(|| load_tsconfig(input.project_files, "jsconfig.json", &mut warnings)),
        },
        python_roots: python_roots(options, &head),
        go_modules: load_go_modules(input.project_files, &mut warnings),
    };

    // Nodes: every head definition and every file's `<module>`.
    let mut nodes = Vec::new();
    let mut index = HashMap::new();
    for file in &head_files {
        let path = &file.arena.file_path;
        let is_test = tests.is_match(path);
        let module = std::iter::once((MODULE_SYMBOL, 1));
        let defs = file
            .definitions
            .iter()
            .map(|d| (d.qualified_name.as_str(), d.span.start_line));
        for (name, line) in module.chain(defs) {
            let key = SymbolKey::new(path.as_str(), name);
            if index.contains_key(&key) {
                continue;
            }
            index.insert(key.clone(), nodes.len());
            nodes.push(NodeInfo {
                key,
                line,
                is_test,
                entry_point: None,
                ghost: false,
            });
        }
    }

    let candidates = candidates(&head_files, options);
    let head_table = Table {
        head: &head,
        overlay: None,
        dirs: &dirs,
        go_dirs: &head_go,
    };
    let ctx = Context {
        head: Resolver {
            table: head_table,
            modules: &modules,
        },
        base: Resolver {
            table: Table {
                head: &head,
                overlay: Some(&overlay),
                dirs: &dirs,
                go_dirs: &all_go,
            },
            modules: &modules,
        },
        candidates: &candidates,
    };

    let files: Vec<&FileIndex<'_>> = head.values().collect();
    #[cfg(feature = "parallel")]
    let outcomes: Vec<FileOutcome> = {
        use rayon::prelude::*;
        files.par_iter().map(|f| file_outcome(&ctx, f)).collect()
    };
    #[cfg(not(feature = "parallel"))]
    let outcomes: Vec<FileOutcome> = files.iter().map(|f| file_outcome(&ctx, f)).collect();

    let mut edge_map: BTreeMap<(usize, usize), EdgeConfidence> = BTreeMap::new();
    let mut dangling: BTreeMap<SymbolKey, Vec<Location>> = BTreeMap::new();
    let mut imports: BTreeMap<String, BTreeSet<SymbolKey>> = BTreeMap::new();
    let mut unresolved_dynamic_calls = 0;
    let mut unresolved_imports = 0;
    let mut node_of = |key: &SymbolKey, nodes: &mut Vec<NodeInfo>| -> usize {
        if let Some(&i) = index.get(key) {
            return i;
        }
        let line = overlay
            .get(key.file_path.as_str())
            .and_then(|f| f.def(&key.qualified_name))
            .map_or(1, |d| d.span.start_line);
        index.insert(key.clone(), nodes.len());
        nodes.push(NodeInfo {
            key: key.clone(),
            line,
            is_test: tests.is_match(&key.file_path),
            entry_point: None,
            ghost: true,
        });
        nodes.len() - 1
    };
    for (file, outcome) in files.iter().zip(outcomes) {
        for (from, to, confidence) in outcome.edges {
            let from = node_of(&SymbolKey::new(file.path, from), &mut nodes);
            let to = node_of(&to, &mut nodes);
            if from != to {
                let slot = edge_map.entry((from, to)).or_insert(confidence);
                *slot = (*slot).max(confidence);
            }
        }
        for (key, location) in outcome.dangling {
            node_of(&key, &mut nodes);
            dangling.entry(key).or_default().push(location);
        }
        if !outcome.imports.is_empty() {
            imports
                .entry(file.path.to_string())
                .or_default()
                .extend(outcome.imports);
        }
        unresolved_dynamic_calls += outcome.unresolved_dynamic;
        unresolved_imports += outcome.unresolved_imports;
    }
    for locations in dangling.values_mut() {
        locations.sort();
        locations.dedup();
    }

    let mut incoming = vec![Vec::new(); nodes.len()];
    let edges: Vec<(usize, usize, EdgeConfidence)> =
        edge_map.into_iter().map(|((f, t), c)| (f, t, c)).collect();
    for &(from, to, confidence) in &edges {
        incoming[to].push((from, confidence));
    }
    for callers in &mut incoming {
        callers.sort_by(|a, b| nodes[a.0].key.cmp(&nodes[b.0].key));
    }

    let mut graph = CallGraph {
        nodes,
        index,
        incoming,
        edges,
        dangling,
        imports,
        public_api: BTreeSet::new(),
        public_files: BTreeSet::new(),
        package_roots: BTreeSet::new(),
        go_private,
        tests,
        unresolved_dynamic_calls,
        unresolved_imports,
        warnings,
    };
    mark_entry_points(&mut graph, &ctx.head, input, options, &configured_files);
    Ok(graph)
}

fn glob_set<'p>(patterns: impl Iterator<Item = &'p String>) -> Result<GlobSet, GraphError> {
    let mut builder = GlobSetBuilder::new();
    for pattern in patterns {
        let glob = GlobBuilder::new(pattern)
            .literal_separator(true)
            .build()
            .map_err(|e| GraphError::InvalidPattern {
                pattern: pattern.clone(),
                message: e.kind().to_string(),
            })?;
        builder.add(glob);
    }
    builder.build().map_err(|e| GraphError::InvalidPattern {
        pattern: String::new(),
        message: e.to_string(),
    })
}

/// Go package directory -> its files, sorted.
fn go_dirs<'t, 'a: 't>(
    files: impl Iterator<Item = &'t FileIndex<'a>>,
) -> BTreeMap<String, Vec<&'a str>> {
    let mut dirs: BTreeMap<String, Vec<&'a str>> = BTreeMap::new();
    for file in files.filter(|f| f.is_go) {
        dirs.entry(dirname(file.path).to_string())
            .or_default()
            .push(file.path);
    }
    for files in dirs.values_mut() {
        files.sort_unstable();
        files.dedup();
    }
    dirs
}

/// `package main`, or a directory below `internal/` (importable only from
/// inside the module) or `testdata/` (ignored by the go tool).
fn is_go_private(file: &FileIndex<'_>) -> bool {
    file.go_package == Some("main")
        || dirname(file.path)
            .split('/')
            .any(|part| part == "internal" || part == "testdata")
}

fn python_roots(options: &GraphOptions, head: &BTreeMap<&str, FileIndex<'_>>) -> Vec<String> {
    match &options.python_source_roots {
        Some(roots) => roots
            .iter()
            .map(|r| join("", r).unwrap_or_default())
            .collect(),
        None => {
            let mut roots = vec![String::new()];
            if head.keys().any(|p| p.starts_with("src/")) {
                roots.push("src".to_string());
            }
            roots
        }
    }
}

fn candidates(files: &[&ParsedFile], options: &GraphOptions) -> Candidates {
    let mut methods: HashMap<String, Vec<SymbolKey>> = HashMap::new();
    let mut top_level: HashMap<String, Vec<SymbolKey>> = HashMap::new();
    for file in files {
        for def in &file.definitions {
            let key = SymbolKey::new(file.arena.file_path.as_str(), def.qualified_name.as_str());
            if def.role == SemanticRole::MethodDef {
                methods.entry(def.name.clone()).or_default().push(key);
            } else if !def.qualified_name.contains('.') {
                top_level.entry(def.name.clone()).or_default().push(key);
            }
        }
    }
    for list in methods.values_mut().chain(top_level.values_mut()) {
        list.sort();
    }
    Candidates {
        methods,
        top_level,
        stoplist: STOPLIST
            .iter()
            .map(|s| s.to_string())
            .chain(options.stoplist_extra.iter().cloned())
            .collect(),
        limit: options.heuristic_candidate_limit,
    }
}

fn location(file: &FileIndex<'_>, r: &SymbolReference) -> Location {
    Location {
        file_path: file.path.to_string(),
        line: r.span.start_line,
        col: r.span.start_col + 1,
    }
}

fn confidence(hops: u32) -> EdgeConfidence {
    if hops == 0 {
        EdgeConfidence::Exact
    } else {
        EdgeConfidence::SameModule
    }
}

/// An import that must resolve inside the repository: a relative TS/JS or
/// Python import, or a Go import path below one of the repository's modules.
fn is_relative(ctx: &Context<'_, '_>, file: &FileIndex<'_>, module: &str) -> bool {
    if file.is_go {
        ctx.head.modules.is_internal_go(module)
    } else if file.is_python {
        module.starts_with('.')
    } else {
        module.starts_with("./") || module.starts_with("../")
    }
}

fn file_outcome(ctx: &Context<'_, '_>, file: &FileIndex<'_>) -> FileOutcome {
    let mut out = FileOutcome::default();
    // Base version of this file, for same-file names removed by the PR.
    let base_scope = ctx.base.table.file(file.path).unwrap_or(file);
    for r in &file.parsed.references {
        match &r.kind {
            ReferenceKind::Import {
                module,
                imported,
                local,
            } => {
                if *imported == ImportedName::SideEffect || (file.is_python && local == "*") {
                    unresolved_module(ctx, file, module, &mut out);
                    continue;
                }
                let binding = Binding {
                    module,
                    imported,
                    local,
                };
                import_outcome(ctx, file, r, &binding, &mut out);
            }
            ReferenceKind::ReExport {
                module,
                imported,
                exported,
            } => {
                let binding = Binding {
                    module,
                    imported,
                    local: exported,
                };
                import_outcome(ctx, file, r, &binding, &mut out);
            }
            ReferenceKind::Call { qualifier }
            | ReferenceKind::New { qualifier }
            | ReferenceKind::JsxElement { qualifier }
            | ReferenceKind::Decorator { qualifier } => {
                use_outcome(
                    ctx,
                    file,
                    base_scope,
                    r,
                    qualifier.as_deref(),
                    true,
                    &mut out,
                );
            }
            ReferenceKind::ValueRef | ReferenceKind::Extends => {
                use_outcome(ctx, file, base_scope, r, None, false, &mut out);
            }
            ReferenceKind::TypeRef { qualifier } => {
                use_outcome(
                    ctx,
                    file,
                    base_scope,
                    r,
                    qualifier.as_deref(),
                    false,
                    &mut out,
                );
            }
        }
    }
    out
}

fn unresolved_module(
    ctx: &Context<'_, '_>,
    file: &FileIndex<'_>,
    module: &str,
    out: &mut FileOutcome,
) {
    if !is_relative(ctx, file, module) {
        return;
    }
    let probe = Binding {
        module,
        imported: &ImportedName::Namespace,
        local: module,
    };
    if ctx.head.binding_module(file, &probe).is_none()
        && ctx.base.binding_module(file, &probe).is_none()
    {
        out.unresolved_imports += 1;
    }
}

/// Imports and re-exports: what they bind, or a dangling reference when the
/// name exists only in base.
fn import_outcome(
    ctx: &Context<'_, '_>,
    file: &FileIndex<'_>,
    r: &SymbolReference,
    binding: &Binding<'_>,
    out: &mut FileOutcome,
) {
    match ctx.head.binding_hit(file, binding, 0) {
        Some((Entity::Symbol(key), _)) => out.imports.push(key),
        Some((Entity::Module(_), _)) => {}
        None => {
            if let Some((Entity::Symbol(key), _)) = ctx.base.binding_hit(file, binding, 0)
                && is_removed(ctx, &key)
            {
                out.dangling.push((key, location(file, r)));
            } else {
                unresolved_module(ctx, file, binding.module, out);
            }
        }
    }
}

/// True when `key` is missing from head, or no longer exported (TS/JS).
fn is_removed(ctx: &Context<'_, '_>, key: &SymbolKey) -> bool {
    match ctx
        .head
        .table
        .file(&key.file_path)
        .map(|f| (f.is_python, f.def(&key.qualified_name)))
    {
        None | Some((_, None)) => true,
        Some((is_python, Some(def))) => !is_python && !def.is_exported,
    }
}

#[allow(clippy::too_many_arguments)]
fn use_outcome(
    ctx: &Context<'_, '_>,
    file: &FileIndex<'_>,
    base_scope: &FileIndex<'_>,
    r: &SymbolReference,
    qualifier: Option<&str>,
    callable: bool,
    out: &mut FileOutcome,
) {
    let from = r.from_symbol.as_str();
    let head = ctx.head.chain(file, file, from, qualifier, &r.target);
    if let Chain::Hit((entity, hops)) = &head {
        if let Entity::Symbol(key) = entity {
            for variant in ctx.head.go_variants(key) {
                out.edges
                    .push((from.to_string(), variant, confidence(*hops)));
            }
            out.edges
                .push((from.to_string(), key.clone(), confidence(*hops)));
        }
        return;
    }
    if let Chain::Hit((Entity::Symbol(key), hops)) =
        ctx.base.chain(file, base_scope, from, qualifier, &r.target)
        && is_removed(ctx, &key)
    {
        out.dangling.push((key.clone(), location(file, r)));
        out.edges.push((from.to_string(), key, confidence(hops)));
        return;
    }
    // An unqualified Go name that is not in the package is a builtin
    // (`len`, `append`) or a local variable: it cannot name a function of
    // another package.
    if head != Chain::Unknown || !callable || (file.is_go && qualifier.is_none()) {
        return;
    }
    let pool = if qualifier.is_some() {
        &ctx.candidates.methods
    } else {
        &ctx.candidates.top_level
    };
    let Some(found) = pool.get(&r.target) else {
        return;
    };
    let found: Vec<&SymbolKey> = found
        .iter()
        .filter(|k| !(k.file_path == file.path && k.qualified_name == from))
        .collect();
    if found.is_empty() {
        return;
    }
    if found.len() > ctx.candidates.limit || ctx.candidates.stoplist.contains(&r.target) {
        out.unresolved_dynamic += 1;
        return;
    }
    for key in found {
        out.edges
            .push((from.to_string(), key.clone(), EdgeConfidence::Heuristic));
    }
}

// ---------------------------------------------------------------------------
// Entry points (SPEC §7.6)
// ---------------------------------------------------------------------------

fn mark_entry_points(
    graph: &mut CallGraph,
    resolver: &Resolver<'_, '_>,
    input: &GraphInput<'_>,
    options: &GraphOptions,
    configured_files: &GlobSet,
) {
    let mut marks: Vec<(SymbolKey, EntryPointKind)> = Vec::new();
    let table = resolver.table;

    for file in table.head.values() {
        // Language hints: route decorators, `app.get(...)`, `__main__`...
        for hint in &file.parsed.entry_points {
            if let Some(key) = local_symbol(resolver, file, &hint.symbol) {
                marks.push((key, hint.kind));
            }
        }
        if configured_files.is_match(file.path) {
            marks.push((
                SymbolKey::new(file.path, MODULE_SYMBOL),
                EntryPointKind::Configured,
            ));
            for def in file.exported_defs() {
                marks.push((
                    SymbolKey::new(file.path, def.qualified_name.as_str()),
                    EntryPointKind::Configured,
                ));
            }
        }
        configured_references(resolver, file, options, &mut marks);
    }

    // package.json: `bin` files are `Main`, `main`/`module`/`exports` files
    // export the public API.
    for (path, text) in input.project_files {
        if path != "package.json" && !path.ends_with("/package.json") {
            continue;
        }
        let Ok(manifest) = serde_json::from_str::<Value>(text) else {
            graph.warnings.push(format!("cannot parse `{path}`"));
            continue;
        };
        let dir = dirname(path);
        let mut bins = Vec::new();
        collect_strings(manifest.get("bin"), &mut bins);
        for bin in bins {
            if let Some(file) = package_source(resolver, dir, &bin) {
                marks.push((SymbolKey::new(file, MODULE_SYMBOL), EntryPointKind::Main));
            }
        }
        let mut entries = Vec::new();
        for field in ["main", "module", "exports"] {
            collect_strings(manifest.get(field), &mut entries);
        }
        for entry in entries {
            if let Some(file) = package_source(resolver, dir, &entry)
                && let Some(index) = table.file(&file)
            {
                graph.package_roots.insert(dir.to_string());
                public_exports(resolver, index, 0, &mut marks, &mut graph.public_files);
            }
        }
    }

    // Python: the `__init__.py` of each top-level package.
    for file in table.head.values() {
        if !file.is_python || !file.path.ends_with("/__init__.py") {
            continue;
        }
        let package = dirname(file.path);
        let parent = dirname(package);
        if !resolver.modules.python_roots.iter().any(|r| *r == parent) {
            continue;
        }
        public_exports(resolver, file, 0, &mut marks, &mut graph.public_files);
    }

    // Go: the package at the root of each module, like a package entry.
    for module in &resolver.modules.go_modules {
        for file in table.go_files(&module.dir) {
            if !is_go_test(file.path) && file.go_package != Some("main") {
                public_exports(resolver, file, 0, &mut marks, &mut graph.public_files);
            }
        }
    }

    for (key, kind) in marks {
        if kind == EntryPointKind::PublicPackageExport {
            graph.public_api.insert(key.clone());
        }
        if let Some(&i) = graph.index.get(&key) {
            let slot = &mut graph.nodes[i].entry_point;
            if slot.is_none() {
                *slot = Some(kind);
            }
        }
    }
}

/// A name used in `file`: one of its definitions or an imported symbol.
fn local_symbol(
    resolver: &Resolver<'_, '_>,
    file: &FileIndex<'_>,
    name: &str,
) -> Option<SymbolKey> {
    if name == MODULE_SYMBOL || file.def(name).is_some() {
        return Some(SymbolKey::new(file.path, name));
    }
    match resolver.name_hit(file, file, MODULE_SYMBOL, name) {
        Some((Entity::Symbol(key), _)) => Some(key),
        _ => None,
    }
}

/// Every symbol a package entry file exposes, through re-exports too.
fn public_exports(
    resolver: &Resolver<'_, '_>,
    file: &FileIndex<'_>,
    depth: u32,
    marks: &mut Vec<(SymbolKey, EntryPointKind)>,
    files: &mut BTreeSet<String>,
) {
    if depth > MAX_INDIRECTION {
        return;
    }
    files.insert(file.path.to_string());
    let kind = EntryPointKind::PublicPackageExport;
    for def in file.exported_defs() {
        if !def.qualified_name.contains('.') {
            marks.push((SymbolKey::new(file.path, def.qualified_name.as_str()), kind));
        }
    }
    if file.is_python {
        let mut names: Vec<&&str> = file.bindings.keys().collect();
        names.sort();
        for name in names {
            if !name.starts_with('_')
                && let Some((Entity::Symbol(key), _)) =
                    resolver.binding_hit(file, &file.bindings[*name], 0)
            {
                marks.push((key, kind));
            }
        }
        return;
    }
    for re in file.reexports() {
        if re.exported == "*" {
            let probe = Binding {
                module: re.module,
                imported: re.imported,
                local: re.exported,
            };
            if let Some(ModuleRef {
                file: Some(target), ..
            }) = resolver.binding_module(file, &probe)
                && let Some(target) = resolver.table.file(&target)
            {
                public_exports(resolver, target, depth + 1, marks, files);
            }
        } else if let Some((Entity::Symbol(key), _)) =
            resolver.export_of(&ModuleRef::file(file.path.to_string()), re.exported, 0)
        {
            marks.push((key, kind));
        }
    }
}

/// `[entry_points] decorators` and `call_patterns`.
fn configured_references(
    resolver: &Resolver<'_, '_>,
    file: &FileIndex<'_>,
    options: &GraphOptions,
    marks: &mut Vec<(SymbolKey, EntryPointKind)>,
) {
    let config = &options.entry_points;
    if config.decorators.is_empty() && config.call_patterns.is_empty() {
        return;
    }
    let arena = &file.parsed.arena;
    for r in &file.parsed.references {
        let (qualifier, is_decorator) = match &r.kind {
            ReferenceKind::Decorator { qualifier } => (qualifier, true),
            ReferenceKind::Call { qualifier } => (qualifier, false),
            _ => continue,
        };
        let written = match qualifier {
            Some(q) => format!("{q}.{}", r.target),
            None => r.target.clone(),
        };
        if is_decorator && config.decorators.contains(&written) {
            // The innermost definition whose span contains the decorator.
            let def = file
                .parsed
                .definitions
                .iter()
                .filter(|d| {
                    d.span.start_byte <= r.span.start_byte && r.span.end_byte <= d.span.end_byte
                })
                .max_by_key(|d| d.span.start_byte);
            if let Some(def) = def {
                marks.push((
                    SymbolKey::new(file.path, def.qualified_name.as_str()),
                    EntryPointKind::Configured,
                ));
            }
        } else if !is_decorator && config.call_patterns.contains(&written) {
            let call = (0..arena.len() as u32).find(|&id| arena.node(id).span == r.span);
            let handler = call
                .and_then(|c| arena.child_by_field(c, "arguments"))
                .and_then(|args| arena.named_children(args).last());
            let Some(handler) = handler else { continue };
            let key = if arena.kind(handler) == "identifier" {
                arena
                    .label(handler)
                    .and_then(|name| local_symbol(resolver, file, name))
            } else {
                Some(SymbolKey::new(file.path, r.from_symbol.as_str()))
            };
            if let Some(key) = key {
                marks.push((key, EntryPointKind::Configured));
            }
        }
    }
}

fn collect_strings(value: Option<&Value>, out: &mut Vec<String>) {
    match value {
        Some(Value::String(s)) => out.push(s.clone()),
        Some(Value::Object(map)) => {
            for v in map.values() {
                collect_strings(Some(v), out);
            }
        }
        Some(Value::Array(items)) => {
            for v in items {
                collect_strings(Some(v), out);
            }
        }
        _ => {}
    }
}

/// The source file behind a `package.json` path such as `./dist/index.js`.
fn package_source(resolver: &Resolver<'_, '_>, dir: &str, entry: &str) -> Option<String> {
    let path = join(dir, entry)?;
    let exists = |p: &str| resolver.table.head.contains_key(p);
    let stem = |p: &str| {
        p.rsplit_once('.')
            .filter(|(_, ext)| !ext.contains('/'))
            .map_or(p.to_string(), |(s, _)| s.to_string())
    };
    if let Some(file) = ts_file(&path, &exists).or_else(|| ts_file(&stem(&path), &exists)) {
        return Some(file);
    }
    let relative = path
        .strip_prefix(dir)
        .unwrap_or(&path)
        .trim_start_matches('/');
    BUILD_DIRS.iter().find_map(|build| {
        let rest = relative.strip_prefix(build)?;
        let rest = FORMAT_DIRS
            .iter()
            .find_map(|f| rest.strip_prefix(f))
            .unwrap_or(rest);
        SOURCE_DIRS.iter().find_map(|source_dir| {
            let source = join(dir, &format!("{source_dir}{rest}"))?;
            ts_file(&stem(&source), &exists)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_test_patterns() {
        let set = glob_set(
            DEFAULT_TEST_PATTERNS
                .iter()
                .map(|p| p.to_string())
                .collect::<Vec<_>>()
                .iter(),
        )
        .unwrap();
        for path in [
            "src/tax.test.ts",
            "tax.spec.js",
            "src/__tests__/a.ts",
            "tests/test_x.py",
            "pkg/test_pricing.py",
            "pkg/pricing_test.py",
            "conftest.py",
            "pricing/pricing_test.go",
        ] {
            assert!(set.is_match(path), "{path}");
        }
        for path in [
            "src/tax.ts",
            "src/testing.py",
            "src/contest.py",
            "pricing/testing.go",
        ] {
            assert!(!set.is_match(path), "{path}");
        }
    }
}
