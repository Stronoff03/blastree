//! Per-file symbol indexes and name resolution across files (SPEC §7.2–7.3).

use std::collections::{BTreeMap, HashMap, HashSet};

use blastree_ast::{
    AstArena, ImportedName, LanguageId, MODULE_SYMBOL, ParsedFile, ReferenceKind, SemanticRole,
    SymbolDef,
};

use crate::{
    model::SymbolKey,
    resolve::{ModuleRef, ModuleResolver, dirname, py_submodule},
};

/// Barrel re-exports, Python import chains and inheritance are followed this
/// many levels deep.
pub(crate) const MAX_INDIRECTION: u32 = 5;

/// An import binding of a local name.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Binding<'a> {
    pub module: &'a str,
    pub imported: &'a ImportedName,
    pub local: &'a str,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ReExport<'a> {
    pub module: &'a str,
    pub imported: &'a ImportedName,
    pub exported: &'a str,
}

pub(crate) struct FileIndex<'a> {
    pub parsed: &'a ParsedFile,
    pub path: &'a str,
    pub is_python: bool,
    pub is_go: bool,
    /// Go: the name in the `package` clause.
    pub go_package: Option<&'a str>,
    /// Go: method qualified name -> receiver variable (`c` in
    /// `func (c *Client) Do()`).
    receivers: HashMap<&'a str, &'a str>,
    pub defs: HashMap<&'a str, &'a SymbolDef>,
    /// TS/JS: export name -> definition.
    exports: HashMap<&'a str, &'a SymbolDef>,
    pub bindings: HashMap<&'a str, Binding<'a>>,
    reexports: Vec<ReExport<'a>>,
    /// Python `from m import *`, Go `import . "m"`.
    star_imports: Vec<&'a str>,
    /// Class qualified name -> base class names.
    extends: HashMap<&'a str, Vec<&'a str>>,
}

impl<'a> FileIndex<'a> {
    pub(crate) fn new(parsed: &'a ParsedFile) -> Self {
        let arena = &parsed.arena;
        let is_python = arena.language == LanguageId::Python;
        let is_go = arena.language == LanguageId::Go;
        let mut defs = HashMap::new();
        let mut exports = HashMap::new();
        let mut receivers = HashMap::new();
        for def in &parsed.definitions {
            defs.entry(def.qualified_name.as_str()).or_insert(def);
            for name in &def.export_names {
                exports.entry(name.as_str()).or_insert(def);
            }
            if is_go
                && def.role == SemanticRole::MethodDef
                && let Some(receiver) = go_receiver_name(arena, def)
            {
                receivers.insert(def.qualified_name.as_str(), receiver);
            }
        }
        let mut bindings = HashMap::new();
        let mut reexports = Vec::new();
        let mut star_imports = Vec::new();
        let mut extends: HashMap<&str, Vec<&str>> = HashMap::new();
        for r in &parsed.references {
            match &r.kind {
                ReferenceKind::Import {
                    module,
                    imported,
                    local,
                } => {
                    if (is_python || is_go) && local == "*" {
                        star_imports.push(module.as_str());
                    } else if !local.is_empty() && *imported != ImportedName::SideEffect {
                        bindings.entry(local.as_str()).or_insert(Binding {
                            module,
                            imported,
                            local,
                        });
                    }
                }
                ReferenceKind::ReExport {
                    module,
                    imported,
                    exported,
                } => reexports.push(ReExport {
                    module,
                    imported,
                    exported,
                }),
                ReferenceKind::Extends => extends
                    .entry(r.from_symbol.as_str())
                    .or_default()
                    .push(r.target.as_str()),
                _ => {}
            }
        }
        Self {
            parsed,
            path: &parsed.arena.file_path,
            is_python,
            is_go,
            go_package: is_go.then(|| go_package_name(arena)).flatten(),
            receivers,
            defs,
            exports,
            bindings,
            reexports,
            star_imports,
            extends,
        }
    }

    pub(crate) fn def(&self, qualified_name: &str) -> Option<&'a SymbolDef> {
        self.defs.get(qualified_name).copied()
    }

    /// Exported definitions (TS/JS export names, Python public names).
    pub(crate) fn exported_defs(&self) -> impl Iterator<Item = &'a SymbolDef> + '_ {
        self.parsed.definitions.iter().filter(|d| d.is_exported)
    }

    pub(crate) fn reexports(&self) -> &[ReExport<'a>] {
        &self.reexports
    }
}

/// The name in a Go file's `package` clause.
fn go_package_name(arena: &AstArena) -> Option<&str> {
    let clause = arena
        .children(arena.root)
        .iter()
        .copied()
        .find(|&c| arena.kind(c) == "package_clause")?;
    arena
        .named_children(clause)
        .next()
        .and_then(|n| arena.label(n))
}

/// The receiver variable of a Go method; none for `func (*T) M()` or `_`.
fn go_receiver_name<'a>(arena: &'a AstArena, def: &SymbolDef) -> Option<&'a str> {
    let list = arena.child_by_field(def.node, "receiver")?;
    let param = arena.named_children(list).next()?;
    let name = arena.label(arena.child_by_field(param, "name")?)?;
    (name != "_").then_some(name)
}

/// Go test files belong to their package only for the `go test` build.
pub(crate) fn is_go_test(path: &str) -> bool {
    path.ends_with("_test.go")
}

/// Head indexes, optionally overlaid with base versions of changed files.
#[derive(Clone, Copy)]
pub(crate) struct Table<'t, 'a> {
    pub head: &'t BTreeMap<&'a str, FileIndex<'a>>,
    pub overlay: Option<&'t BTreeMap<&'a str, FileIndex<'a>>>,
    pub dirs: &'t HashSet<String>,
    /// Go package directory -> its `.go` files (test files too), sorted.
    pub go_dirs: &'t BTreeMap<String, Vec<&'a str>>,
}

impl<'t, 'a> Table<'t, 'a> {
    pub(crate) fn file(&self, path: &str) -> Option<&'t FileIndex<'a>> {
        self.overlay
            .and_then(|o| o.get(path))
            .or_else(|| self.head.get(path))
    }

    fn exists(&self, path: &str) -> bool {
        self.file(path).is_some()
    }

    fn has_dir(&self, dir: &str) -> bool {
        self.dirs.contains(dir)
    }

    /// The Go files of a package directory, in path order.
    pub(crate) fn go_files(&self, dir: &str) -> Vec<&'t FileIndex<'a>> {
        self.go_dirs
            .get(dir)
            .into_iter()
            .flatten()
            .filter_map(|p| self.file(p))
            .collect()
    }

    /// A directory with at least one non-test Go file: an importable package.
    fn has_go_package(&self, dir: &str) -> bool {
        self.go_dirs
            .get(dir)
            .is_some_and(|files| files.iter().any(|p| !is_go_test(p)))
    }

    /// The other files of `file`'s Go package: the same directory and
    /// `package` clause. Test files are visible only from test files.
    pub(crate) fn go_siblings(&self, file: &FileIndex<'_>) -> Vec<&'t FileIndex<'a>> {
        let from_test = is_go_test(file.path);
        self.go_files(dirname(file.path))
            .into_iter()
            .filter(|f| {
                f.path != file.path
                    && f.go_package == file.go_package
                    && (from_test || !is_go_test(f.path))
            })
            .collect()
    }
}

/// What a name resolves to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Entity {
    Module(ModuleRef),
    Symbol(SymbolKey),
}

/// A resolution with the number of indirect steps taken (0 = direct).
pub(crate) type Hit = (Entity, u32);

/// Outcome of resolving a (possibly qualified) name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Chain {
    Hit(Hit),
    /// The object's type is unknown: a candidate for heuristic matching.
    Unknown,
    /// The name is bound to a module that is not in the repository.
    External,
    /// A repository module was found but does not provide the name.
    Missing,
}

pub(crate) struct Resolver<'t, 'a> {
    pub table: Table<'t, 'a>,
    pub modules: &'t ModuleResolver,
}

impl<'a> Resolver<'_, 'a> {
    fn module_for(&self, from: &FileIndex<'_>, spec: &str) -> Option<ModuleRef> {
        let exists = |p: &str| self.table.exists(p);
        if from.is_go {
            let has_package = |d: &str| self.table.has_go_package(d);
            return self.modules.resolve_go(spec, &has_package);
        }
        if from.is_python {
            let has_dir = |d: &str| self.table.has_dir(d);
            self.modules.resolve_py(from.path, spec, &exists, &has_dir)
        } else {
            self.modules.resolve_ts(from.path, spec, &exists)
        }
    }

    /// The module an import binding refers to; `import a.b` binds `a`.
    pub(crate) fn binding_module(
        &self,
        from: &FileIndex<'_>,
        b: &Binding<'_>,
    ) -> Option<ModuleRef> {
        let spec = match b.imported {
            ImportedName::Namespace
                if from.is_python
                    && b.module != b.local
                    && b.module.starts_with(&format!("{}.", b.local)) =>
            {
                b.local
            }
            _ => b.module,
        };
        self.module_for(from, spec)
    }

    pub(crate) fn binding_hit(
        &self,
        from: &FileIndex<'_>,
        b: &Binding<'_>,
        depth: u32,
    ) -> Option<Hit> {
        let module = self.binding_module(from, b)?;
        match b.imported {
            ImportedName::Named(name) => self.export_of(&module, name, depth),
            ImportedName::Default => self.export_of(&module, "default", depth),
            ImportedName::Namespace => Some((Entity::Module(module), 0)),
            ImportedName::SideEffect => None,
        }
    }

    /// The symbol or submodule a module provides under `name`.
    pub(crate) fn export_of(&self, module: &ModuleRef, name: &str, depth: u32) -> Option<Hit> {
        if depth > MAX_INDIRECTION {
            return None;
        }
        if module.go {
            // An exported package-level name of a non-test file.
            let dir = module.package_dir.as_deref()?;
            return self
                .table
                .go_files(dir)
                .into_iter()
                .filter(|f| !is_go_test(f.path))
                .find_map(|f| {
                    f.def(name)
                        .filter(|d| d.is_exported && !d.qualified_name.contains('.'))
                        .map(|d| (symbol(f.path, d), 0))
                });
        }
        let file = module.file.as_deref().and_then(|f| self.table.file(f));
        let is_python = file.map_or(module.package_dir.is_some(), |f| f.is_python);
        if is_python {
            // `from pkg import mod`: a submodule first, then a name.
            if let Some(dir) = &module.package_dir {
                let exists = |p: &str| self.table.exists(p);
                let has_dir = |d: &str| self.table.has_dir(d);
                if let Some(sub) = py_submodule(dir, name, &exists, &has_dir) {
                    return Some((Entity::Module(sub), 0));
                }
            }
            let file = file?;
            if !name.contains('.')
                && let Some(def) = file.def(name)
            {
                return Some((symbol(file.path, def), 0));
            }
            if let Some(b) = file.bindings.get(name) {
                return self
                    .binding_hit(file, b, depth + 1)
                    .map(|(e, h)| (e, h + 1));
            }
            return file.star_imports.iter().find_map(|star| {
                let m = self.module_for(file, star)?;
                self.export_of(&m, name, depth + 1).map(|(e, h)| (e, h + 1))
            });
        }

        let file = file?;
        if let Some(def) = file.exports.get(name) {
            return Some((symbol(file.path, def), 0));
        }
        for re in file.reexports.iter().filter(|r| r.exported == name) {
            let Some(target) = self.module_for(file, re.module) else {
                continue;
            };
            let hit = match re.imported {
                ImportedName::Named(n) => self.export_of(&target, n, depth + 1),
                ImportedName::Default => self.export_of(&target, "default", depth + 1),
                ImportedName::Namespace => Some((Entity::Module(target), 0)),
                ImportedName::SideEffect => None,
            };
            if let Some((e, h)) = hit {
                return Some((e, h + 1));
            }
        }
        if name == "default" {
            return None;
        }
        file.reexports
            .iter()
            .filter(|r| r.exported == "*" && *r.imported == ImportedName::Namespace)
            .find_map(|re| {
                let target = self.module_for(file, re.module)?;
                self.export_of(&target, name, depth + 1)
                    .map(|(e, h)| (e, h + 1))
            })
    }

    /// An unqualified name as seen from `from_symbol`: an enclosing or
    /// top-level definition of `scope`, a Go package-level definition in
    /// another file of the package (indirect), then an import binding of
    /// `ctx`.
    pub(crate) fn name_hit(
        &self,
        ctx: &FileIndex<'_>,
        scope: &FileIndex<'_>,
        from_symbol: &str,
        name: &str,
    ) -> Option<Hit> {
        for prefix in scopes(from_symbol) {
            let qualified = if prefix.is_empty() {
                name.to_string()
            } else {
                format!("{prefix}.{name}")
            };
            if let Some(def) = scope.def(&qualified)
                && def.role != SemanticRole::MethodDef
            {
                return Some((symbol(scope.path, def), 0));
            }
        }
        if scope.is_go
            && let Some(hit) = self.table.go_siblings(scope).into_iter().find_map(|f| {
                f.def(name)
                    .filter(|d| d.role != SemanticRole::MethodDef)
                    .map(|d| (symbol(f.path, d), 1))
            })
        {
            return Some(hit);
        }
        if let Some(b) = ctx.bindings.get(name) {
            return self.binding_hit(ctx, b, 0);
        }
        ctx.star_imports.iter().find_map(|star| {
            let m = self.module_for(ctx, star)?;
            self.export_of(&m, name, 1).map(|(e, h)| (e, h + 1))
        })
    }

    /// A member of a module or class; inherited members count as indirect.
    pub(crate) fn member_hit(&self, entity: &Entity, name: &str, depth: u32) -> Option<Hit> {
        match entity {
            Entity::Module(m) => self.export_of(m, name, depth),
            Entity::Symbol(key) => {
                if depth > MAX_INDIRECTION || !self.is_class(key) {
                    return None;
                }
                let file = self.table.file(&key.file_path)?;
                let qualified = format!("{}.{name}", key.qualified_name);
                if let Some(def) = file.def(&qualified) {
                    return Some((symbol(file.path, def), 0));
                }
                // Go methods may be declared in any file of the package.
                if file.is_go
                    && let Some(hit) = self
                        .table
                        .go_siblings(file)
                        .into_iter()
                        .find_map(|f| f.def(&qualified).map(|d| (symbol(f.path, d), 1)))
                {
                    return Some(hit);
                }
                self.base_classes(key).into_iter().find_map(|base| {
                    self.member_hit(&Entity::Symbol(base), name, depth + 1)
                        .map(|(e, h)| (e, h + 1))
                })
            }
        }
    }

    /// A type that can have members: a class or interface, or any Go named
    /// type (`type Celsius float64` can have methods too).
    fn is_class(&self, key: &SymbolKey) -> bool {
        let Some(file) = self.table.file(&key.file_path) else {
            return false;
        };
        file.def(&key.qualified_name).is_some_and(|d| {
            matches!(
                d.role,
                SemanticRole::ClassOrStructDef | SemanticRole::InterfaceOrTraitDef
            ) || (file.is_go && d.role == SemanticRole::TypeAliasDef)
        })
    }

    /// `c` in `c.helper()` inside `func (c *Client) Do()`: the receiver's
    /// type, which may be declared in another file of the package.
    fn go_receiver(
        &self,
        ctx: &FileIndex<'_>,
        scope: &FileIndex<'_>,
        from_symbol: &str,
        name: &str,
    ) -> Option<Hit> {
        if scope.receivers.get(from_symbol) != Some(&name) {
            return None;
        }
        let type_name = from_symbol.split('.').next()?;
        match self.name_hit(ctx, scope, MODULE_SYMBOL, type_name)? {
            hit @ (Entity::Symbol(_), _) => Some(hit),
            _ => None,
        }
    }

    /// Other definitions of a Go symbol with the same name in its package:
    /// files for other platforms or build tags (`open_linux.go`,
    /// `open_windows.go`). A call reaches whichever one is built.
    pub(crate) fn go_variants(&self, key: &SymbolKey) -> Vec<SymbolKey> {
        let Some(file) = self.table.file(&key.file_path) else {
            return Vec::new();
        };
        if !file.is_go {
            return Vec::new();
        }
        self.table
            .go_siblings(file)
            .into_iter()
            .filter_map(|f| {
                f.def(&key.qualified_name)
                    .map(|d| SymbolKey::new(f.path, d.qualified_name.as_str()))
            })
            .collect()
    }

    pub(crate) fn base_classes(&self, class: &SymbolKey) -> Vec<SymbolKey> {
        let Some(file) = self.table.file(&class.file_path) else {
            return Vec::new();
        };
        let Some(bases) = file.extends.get(class.qualified_name.as_str()) else {
            return Vec::new();
        };
        bases
            .iter()
            .filter_map(
                |base| match self.name_hit(file, file, &class.qualified_name, base) {
                    Some((Entity::Symbol(k), _)) if k != *class => Some(k),
                    _ => None,
                },
            )
            .collect()
    }

    /// The innermost class around `from_symbol` (the symbol itself included).
    fn enclosing_class(&self, scope: &FileIndex<'_>, from_symbol: &str) -> Option<SymbolKey> {
        let mut current = Some(from_symbol);
        while let Some(q) = current {
            if let Some(def) = scope.def(q)
                && def.role == SemanticRole::ClassOrStructDef
            {
                return Some(SymbolKey::new(scope.path, q));
            }
            current = q.rfind('.').map(|i| &q[..i]);
        }
        None
    }

    /// Resolves `qualifier.target` (or `target`) written in `from_symbol`.
    /// `ctx` provides the import bindings, `scope` the same-file definitions
    /// (they differ when resolving against base versions).
    pub(crate) fn chain(
        &self,
        ctx: &FileIndex<'_>,
        scope: &FileIndex<'_>,
        from_symbol: &str,
        qualifier: Option<&str>,
        target: &str,
    ) -> Chain {
        let Some(qualifier) = qualifier else {
            if let Some(hit) = self.name_hit(ctx, scope, from_symbol, target) {
                return Chain::Hit(hit);
            }
            return self.unbound_or_external(ctx, target);
        };
        if qualifier.contains(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$' || c == '.'))
        {
            return Chain::Unknown;
        }
        let mut segments = qualifier.split('.');
        let first = segments.next().unwrap_or_default();
        let (mut entity, mut hops) = match first {
            // Go has no `this`: a method's receiver is an ordinary name.
            name if scope.is_go => match self
                .go_receiver(ctx, scope, from_symbol, name)
                .or_else(|| self.name_hit(ctx, scope, from_symbol, name))
            {
                Some(hit) => hit,
                None => return self.unbound_or_external(ctx, name),
            },
            "this" | "self" | "cls" => match self.enclosing_class(scope, from_symbol) {
                Some(class) => (Entity::Symbol(class), 0),
                None => return Chain::Unknown,
            },
            "super" => {
                let Some(class) = self.enclosing_class(scope, from_symbol) else {
                    return Chain::Unknown;
                };
                match self.base_classes(&class).into_iter().next() {
                    Some(base) => (Entity::Symbol(base), 1),
                    None => return Chain::Unknown,
                }
            }
            name => match self.name_hit(ctx, scope, from_symbol, name) {
                Some(hit) => hit,
                None => return self.unbound_or_external(ctx, name),
            },
        };
        for segment in segments.chain(std::iter::once(target)) {
            match self.member_hit(&entity, segment, 0) {
                Some((e, h)) => {
                    entity = e;
                    hops += h;
                }
                None if matches!(entity, Entity::Module(_)) => return Chain::Missing,
                None => return Chain::Unknown,
            }
        }
        Chain::Hit((entity, hops))
    }

    /// A name that did not resolve: bound to a module outside the repository
    /// or to a missing name, or not bound at all.
    fn unbound_or_external(&self, ctx: &FileIndex<'_>, name: &str) -> Chain {
        match ctx.bindings.get(name) {
            Some(b) if self.binding_module(ctx, b).is_none() => Chain::External,
            Some(_) => Chain::Missing,
            None => Chain::Unknown,
        }
    }
}

fn symbol(path: &str, def: &SymbolDef) -> Entity {
    Entity::Symbol(SymbolKey::new(path, def.qualified_name.as_str()))
}

/// `A.b` -> `["A.b", "A", ""]`; `<module>` -> `[""]`.
fn scopes(from_symbol: &str) -> Vec<&str> {
    let mut out = Vec::new();
    if from_symbol != MODULE_SYMBOL {
        let mut current = from_symbol;
        loop {
            out.push(current);
            match current.rfind('.') {
                Some(i) => current = &current[..i],
                None => break,
            }
        }
    }
    out.push("");
    out
}

#[cfg(test)]
mod tests {
    use super::scopes;

    #[test]
    fn scope_prefixes() {
        assert_eq!(scopes("A.b"), ["A.b", "A", ""]);
        assert_eq!(scopes("<module>"), [""]);
    }
}
