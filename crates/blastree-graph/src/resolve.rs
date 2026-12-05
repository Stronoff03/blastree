//! Module resolution for TypeScript/JavaScript, Python and Go (SPEC §7.2).
//!
//! Paths are repository-relative with `/` separators; the root directory is
//! the empty string. Whether a file exists is asked through a callback, so the
//! same resolver works on the head tree and on the base overlay.

use std::collections::BTreeMap;

use serde_json::Value;

/// A resolved module. TypeScript modules are files; a Python module is a file,
/// a package (`__init__.py` plus its directory) or a namespace package (a
/// directory only); a Go package is a directory.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct ModuleRef {
    pub file: Option<String>,
    /// Python package directory whose submodules can be looked up, or the
    /// directory of a Go package.
    pub package_dir: Option<String>,
    /// A Go package: its members are the exported names of its files.
    pub go: bool,
}

impl ModuleRef {
    pub(crate) fn file(path: String) -> Self {
        Self {
            file: Some(path),
            package_dir: None,
            go: false,
        }
    }

    fn go_package(dir: String) -> Self {
        Self {
            file: None,
            package_dir: Some(dir),
            go: true,
        }
    }
}

/// A Go module of the repository: the `module` path of a `go.mod` and its
/// directory, or a `replace` directive that points into the repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GoModule {
    pub path: String,
    /// Repository-relative directory (`""` for the root).
    pub dir: String,
}

const TS_EXTENSIONS: [&str; 9] = [
    ".ts", ".tsx", ".d.ts", ".js", ".jsx", ".mjs", ".cjs", ".mts", ".cts",
];
const TS_INDEX: [&str; 4] = ["/index.ts", "/index.tsx", "/index.js", "/index.jsx"];
/// `./x.js` in ESM TypeScript refers to `x.ts`.
const TS_SOURCE_FOR_JS: [(&str, &[&str]); 4] = [
    (".js", &[".ts", ".tsx"]),
    (".jsx", &[".tsx"]),
    (".mjs", &[".mts"]),
    (".cjs", &[".cts"]),
];
const MAX_EXTENDS: usize = 10;

/// `compilerOptions.baseUrl` and `paths` of the effective tsconfig.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct TsConfig {
    /// Repository-relative directory.
    pub base_url: Option<String>,
    /// Pattern (at most one `*`) -> targets, relative to `paths_base`.
    pub paths: Vec<(String, Vec<String>)>,
    pub paths_base: String,
}

pub(crate) struct ModuleResolver {
    pub ts: Option<TsConfig>,
    pub python_roots: Vec<String>,
    /// Sorted by path, longest first, so nested modules win.
    pub go_modules: Vec<GoModule>,
}

impl ModuleResolver {
    /// Resolves a TS/JS import specifier written in `from_file`.
    pub(crate) fn resolve_ts(
        &self,
        from_file: &str,
        spec: &str,
        exists: &dyn Fn(&str) -> bool,
    ) -> Option<ModuleRef> {
        if spec.starts_with("./") || spec.starts_with("../") || spec == "." || spec == ".." {
            let target = join(dirname(from_file), spec)?;
            return ts_file(&target, exists).map(ModuleRef::file);
        }
        if spec.starts_with('/') {
            return None;
        }
        let ts = self.ts.as_ref()?;
        // `paths`: the pattern with the longest prefix wins, as in tsc.
        let mut best: Option<(usize, &str, &Vec<String>)> = None;
        for (pattern, targets) in &ts.paths {
            if let Some(capture) = match_pattern(pattern, spec) {
                let prefix = pattern.find('*').unwrap_or(pattern.len());
                if best.is_none_or(|(p, _, _)| prefix > p) {
                    best = Some((prefix, capture, targets));
                }
            }
        }
        if let Some((_, capture, targets)) = best {
            for target in targets {
                let path = target.replacen('*', capture, 1);
                if let Some(joined) = join(&ts.paths_base, &path)
                    && let Some(file) = ts_file(&joined, exists)
                {
                    return Some(ModuleRef::file(file));
                }
            }
        }
        let base = ts.base_url.as_deref()?;
        let joined = join(base, spec)?;
        ts_file(&joined, exists).map(ModuleRef::file)
    }

    /// Resolves a Python module name (`pkg.mod`, `.mod`, `..`) imported in
    /// `from_file`.
    pub(crate) fn resolve_py(
        &self,
        from_file: &str,
        module: &str,
        exists: &dyn Fn(&str) -> bool,
        has_dir: &dyn Fn(&str) -> bool,
    ) -> Option<ModuleRef> {
        let dots = module.chars().take_while(|&c| c == '.').count();
        let rest = module[dots..].replace('.', "/");
        if dots > 0 {
            let mut dir = dirname(from_file).to_string();
            for _ in 1..dots {
                dir = parent_dir(&dir)?.to_string();
            }
            let base = if rest.is_empty() {
                dir
            } else {
                join_plain(&dir, &rest)
            };
            return py_module(&base, exists, has_dir);
        }
        if rest.is_empty() {
            return None;
        }
        self.python_roots
            .iter()
            .find_map(|root| py_module(&join_plain(root, &rest), exists, has_dir))
    }
}

impl ModuleResolver {
    /// Resolves a Go import path to a package directory of the repository.
    /// `has_package` says whether a directory holds Go files.
    pub(crate) fn resolve_go(
        &self,
        import: &str,
        has_package: &dyn Fn(&str) -> bool,
    ) -> Option<ModuleRef> {
        let module = self.go_module_of(import)?;
        let rest = import[module.path.len()..].trim_start_matches('/');
        let dir = join(&module.dir, rest)?;
        has_package(&dir).then(|| ModuleRef::go_package(dir))
    }

    /// True when `import` names a package inside one of the repository's Go
    /// modules (whether or not the package exists).
    pub(crate) fn is_internal_go(&self, import: &str) -> bool {
        self.go_module_of(import).is_some()
    }

    fn go_module_of(&self, import: &str) -> Option<&GoModule> {
        self.go_modules.iter().find(|m| {
            import == m.path
                || import
                    .strip_prefix(m.path.as_str())
                    .is_some_and(|rest| rest.starts_with('/'))
        })
    }
}

/// The Go modules declared by the `go.mod` files among the project files:
/// each `module` path, plus `replace` directives whose target is a directory
/// inside the repository. A `go.mod` without a `module` line becomes a
/// warning.
pub(crate) fn load_go_modules(
    project_files: &BTreeMap<String, String>,
    warnings: &mut Vec<String>,
) -> Vec<GoModule> {
    let mut modules = Vec::new();
    let mut replaces = Vec::new();
    for (path, text) in project_files {
        if path != "go.mod" && !path.ends_with("/go.mod") {
            continue;
        }
        let dir = dirname(path);
        let mut module = None;
        let mut in_replace_block = false;
        for line in text.lines() {
            let line = line.split("//").next().unwrap_or_default().trim();
            if in_replace_block {
                if line == ")" {
                    in_replace_block = false;
                } else {
                    replaces.extend(go_replace(dir, line));
                }
                continue;
            }
            let mut words = line.splitn(2, char::is_whitespace);
            match (words.next(), words.next().map(str::trim)) {
                (Some("module"), Some(name)) if module.is_none() => {
                    module = Some(unquote(name).to_string());
                }
                (Some("replace"), Some("(")) => in_replace_block = true,
                (Some("replace"), Some(rest)) => replaces.extend(go_replace(dir, rest)),
                _ => {}
            }
        }
        match module {
            Some(name) if !name.is_empty() => modules.push(GoModule {
                path: name,
                dir: dir.to_string(),
            }),
            _ => warnings.push(format!("`{path}` has no module path")),
        }
    }
    // A module declared in the repository wins over a replace of the same path.
    for replace in replaces {
        if !modules.iter().any(|m| m.path == replace.path) {
            modules.push(replace);
        }
    }
    modules.sort_by(|a, b| {
        b.path
            .len()
            .cmp(&a.path.len())
            .then_with(|| a.path.cmp(&b.path))
            .then_with(|| a.dir.cmp(&b.dir))
    });
    modules.dedup_by(|a, b| a.path == b.path);
    modules
}

/// `example.com/x v1.2.0 => ../x`: a replacement by a local directory.
fn go_replace(dir: &str, spec: &str) -> Option<GoModule> {
    let (left, right) = spec.split_once("=>")?;
    let path = unquote(left.split_whitespace().next()?);
    let target = unquote(right.split_whitespace().next()?);
    if !(target.starts_with("./") || target.starts_with("../")) {
        return None;
    }
    Some(GoModule {
        path: path.to_string(),
        dir: join(dir, target)?,
    })
}

fn unquote(s: &str) -> &str {
    s.trim_matches(|c| c == '"' || c == '`')
}

/// A Python submodule `name` of a package directory.
pub(crate) fn py_submodule(
    package_dir: &str,
    name: &str,
    exists: &dyn Fn(&str) -> bool,
    has_dir: &dyn Fn(&str) -> bool,
) -> Option<ModuleRef> {
    py_module(&join_plain(package_dir, name), exists, has_dir)
}

fn py_module(
    base: &str,
    exists: &dyn Fn(&str) -> bool,
    has_dir: &dyn Fn(&str) -> bool,
) -> Option<ModuleRef> {
    let file = format!("{base}.py");
    if !base.is_empty() && exists(&file) {
        return Some(ModuleRef::file(file));
    }
    let init = join_plain(base, "__init__.py");
    if exists(&init) {
        return Some(ModuleRef {
            file: Some(init),
            package_dir: Some(base.to_string()),
            go: false,
        });
    }
    has_dir(base).then(|| ModuleRef {
        file: None,
        package_dir: Some(base.to_string()),
        go: false,
    })
}

/// The first existing file for a TS/JS module path (SPEC §7.2 order).
pub(crate) fn ts_file(path: &str, exists: &dyn Fn(&str) -> bool) -> Option<String> {
    let mut candidates = vec![path.to_string()];
    candidates.extend(TS_EXTENSIONS.iter().map(|e| format!("{path}{e}")));
    candidates.extend(TS_INDEX.iter().map(|e| format!("{path}{e}")));
    for (js, sources) in TS_SOURCE_FOR_JS {
        if let Some(stem) = path.strip_suffix(js) {
            candidates.extend(sources.iter().map(|e| format!("{stem}{e}")));
        }
    }
    candidates.into_iter().find(|c| !c.is_empty() && exists(c))
}

/// The `*` capture of `spec` against a `paths` pattern.
fn match_pattern<'s>(pattern: &str, spec: &'s str) -> Option<&'s str> {
    match pattern.split_once('*') {
        None => (pattern == spec).then_some(""),
        Some((prefix, suffix)) => {
            let rest = spec.strip_prefix(prefix)?;
            let capture = rest.strip_suffix(suffix)?;
            Some(capture)
        }
    }
}

// ---------------------------------------------------------------------------
// Paths
// ---------------------------------------------------------------------------

/// Directory of a file path (`""` for files at the root).
pub(crate) fn dirname(path: &str) -> &str {
    path.rfind('/').map_or("", |i| &path[..i])
}

fn parent_dir(dir: &str) -> Option<&str> {
    if dir.is_empty() {
        None
    } else {
        Some(dirname(dir))
    }
}

fn join_plain(dir: &str, rest: &str) -> String {
    if dir.is_empty() || dir == "." {
        rest.to_string()
    } else if rest.is_empty() {
        dir.to_string()
    } else {
        format!("{dir}/{rest}")
    }
}

/// Joins and normalizes `.`/`..`; `None` when the path leaves the repository.
pub(crate) fn join(dir: &str, rest: &str) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    for part in dir.split('/').chain(rest.split('/')) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            p => parts.push(p),
        }
    }
    Some(parts.join("/"))
}

// ---------------------------------------------------------------------------
// tsconfig
// ---------------------------------------------------------------------------

/// Loads the effective `baseUrl`/`paths` from `path`, following repository
/// `extends` chains. Problems become warnings.
pub(crate) fn load_tsconfig(
    files: &BTreeMap<String, String>,
    path: &str,
    warnings: &mut Vec<String>,
) -> Option<TsConfig> {
    // Leaf first.
    let mut chain: Vec<(String, Value)> = Vec::new();
    let mut current = path.to_string();
    loop {
        let Some(text) = files.get(&current) else {
            if chain.is_empty() {
                return None;
            }
            break;
        };
        let value = match serde_json::from_str::<Value>(&strip_jsonc(text)) {
            Ok(v) => v,
            Err(e) => {
                warnings.push(format!("cannot parse `{current}`: {e}"));
                break;
            }
        };
        let extends = match value.get("extends") {
            Some(Value::String(s)) => Some(s.clone()),
            // TypeScript 5 allows an array; the last entry wins, so it is
            // the closest base.
            Some(Value::Array(items)) => items
                .iter()
                .rev()
                .find_map(|v| v.as_str().map(String::from)),
            _ => None,
        };
        chain.push((current.clone(), value));
        let Some(extends) = extends else { break };
        if chain.len() >= MAX_EXTENDS || !(extends.starts_with("./") || extends.starts_with("../"))
        {
            break;
        }
        let Some(mut next) = join(dirname(&current), &extends) else {
            break;
        };
        if !next.ends_with(".json") {
            next.push_str(".json");
        }
        if chain.iter().any(|(p, _)| *p == next) {
            break;
        }
        current = next;
    }

    let mut config = TsConfig::default();
    let mut paths_dir: Option<String> = None;
    // Base first, so the leaf overrides.
    for (file, value) in chain.iter().rev() {
        let Some(options) = value.get("compilerOptions") else {
            continue;
        };
        let dir = dirname(file);
        if let Some(base) = options.get("baseUrl").and_then(Value::as_str) {
            config.base_url = join(dir, base);
        }
        if let Some(Value::Object(paths)) = options.get("paths") {
            config.paths = paths
                .iter()
                .map(|(pattern, targets)| {
                    let targets = targets
                        .as_array()
                        .map(|a| {
                            a.iter()
                                .filter_map(|t| t.as_str().map(String::from))
                                .collect()
                        })
                        .unwrap_or_default();
                    (pattern.clone(), targets)
                })
                .collect();
            paths_dir = Some(dir.to_string());
        }
    }
    config.paths.sort();
    config.paths_base = config.base_url.clone().or(paths_dir).unwrap_or_default();
    Some(config)
}

/// Removes `//` and `/* */` comments and trailing commas from JSONC.
pub(crate) fn strip_jsonc(text: &str) -> String {
    strip_json_pass(&strip_json_pass(text, true), false)
}

/// One string-aware pass: removes comments, or trailing commas.
fn strip_json_pass(text: &str, comments: bool) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    let mut in_string = false;
    while i < chars.len() {
        let c = chars[i];
        if in_string {
            out.push(c);
            if c == '\\' && i + 1 < chars.len() {
                out.push(chars[i + 1]);
                i += 2;
                continue;
            }
            if c == '"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        match c {
            '"' => {
                in_string = true;
                out.push(c);
                i += 1;
            }
            '/' if comments && chars.get(i + 1) == Some(&'/') => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
            }
            '/' if comments && chars.get(i + 1) == Some(&'*') => {
                i += 2;
                while i < chars.len() && !(chars[i] == '*' && chars.get(i + 1) == Some(&'/')) {
                    i += 1;
                }
                i += 2;
            }
            ',' if !comments => {
                let next = chars[i + 1..].iter().find(|c| !c.is_whitespace());
                if !matches!(next, Some('}' | ']')) {
                    out.push(c);
                }
                i += 1;
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exists_in<'a>(files: &'a [&'a str]) -> impl Fn(&str) -> bool + 'a {
        move |p| files.contains(&p)
    }

    #[test]
    fn go_modules_and_packages() {
        let mut files = BTreeMap::new();
        files.insert(
            "go.mod".to_string(),
            "// The shop.
module example.com/shop // trailing

go 1.22

require (
	github.com/x/y v1.0.0
)

replace example.com/tools v0.1.0 => ./third_party/tools
replace (
	github.com/x/y => ../outside
	example.com/vendored => \"./vendored\"
	github.com/z/z => github.com/z/z v2.0.0
)
"
            .to_string(),
        );
        files.insert(
            "plugins/go.mod".to_string(),
            "module example.com/shop/plugins
"
            .to_string(),
        );
        files.insert(
            "broken/go.mod".to_string(),
            "go 1.22
"
            .to_string(),
        );
        let mut warnings = Vec::new();
        let modules = load_go_modules(&files, &mut warnings);
        let listed: Vec<(&str, &str)> = modules
            .iter()
            .map(|m| (m.path.as_str(), m.dir.as_str()))
            .collect();
        assert_eq!(
            listed,
            [
                ("example.com/shop/plugins", "plugins"),
                ("example.com/vendored", "vendored"),
                ("example.com/tools", "third_party/tools"),
                ("example.com/shop", ""),
            ]
        );
        assert_eq!(warnings, ["`broken/go.mod` has no module path"]);

        let resolver = ModuleResolver {
            ts: None,
            python_roots: Vec::new(),
            go_modules: modules,
        };
        let dirs = ["", "pricing", "plugins/stripe", "third_party/tools/lint"];
        let has = |d: &str| dirs.contains(&d);
        let dir = |import: &str| {
            resolver
                .resolve_go(import, &has)
                .and_then(|m| m.package_dir)
        };
        assert_eq!(dir("example.com/shop").as_deref(), Some(""));
        assert_eq!(dir("example.com/shop/pricing").as_deref(), Some("pricing"));
        // The nested module owns its directory.
        assert_eq!(
            dir("example.com/shop/plugins/stripe").as_deref(),
            Some("plugins/stripe")
        );
        assert_eq!(
            dir("example.com/tools/lint").as_deref(),
            Some("third_party/tools/lint")
        );
        assert_eq!(dir("example.com/shop/missing"), None);
        assert_eq!(dir("example.com/shopping"), None);
        assert_eq!(dir("fmt"), None);
        assert!(resolver.is_internal_go("example.com/shop/missing"));
        assert!(!resolver.is_internal_go("example.com/shopping/x"));
        assert!(!resolver.is_internal_go("net/http"));
    }

    #[test]
    fn joins_and_normalizes() {
        assert_eq!(join("src/a", "../b/c").as_deref(), Some("src/b/c"));
        assert_eq!(join("", "./x").as_deref(), Some("x"));
        assert_eq!(join("", "../x"), None);
        assert_eq!(dirname("a/b.ts"), "a");
        assert_eq!(dirname("b.ts"), "");
    }

    #[test]
    fn typescript_relative() {
        let files = [
            "src/tax.ts",
            "src/ui/index.tsx",
            "src/esm.ts",
            "src/types.d.ts",
        ];
        let exists = exists_in(&files);
        let r = ModuleResolver {
            ts: None,
            python_roots: vec![],
            go_modules: vec![],
        };
        let resolve = |spec| {
            r.resolve_ts("src/app.ts", spec, &exists)
                .and_then(|m| m.file)
        };
        assert_eq!(resolve("./tax").as_deref(), Some("src/tax.ts"));
        assert_eq!(resolve("./ui").as_deref(), Some("src/ui/index.tsx"));
        assert_eq!(resolve("./esm.js").as_deref(), Some("src/esm.ts"));
        assert_eq!(resolve("./types").as_deref(), Some("src/types.d.ts"));
        assert_eq!(resolve("./missing"), None);
        assert_eq!(resolve("lodash"), None);
    }

    #[test]
    fn tsconfig_paths_with_jsonc_and_extends() {
        let mut files = BTreeMap::new();
        files.insert(
            "tsconfig.base.json".to_string(),
            r#"{ "compilerOptions": { "baseUrl": "./src", /* base */ } }"#.to_string(),
        );
        files.insert(
            "tsconfig.json".to_string(),
            r#"{
                // app config
                "extends": "./tsconfig.base",
                "compilerOptions": { "paths": { "@lib/*": ["lib/*",], "@core": ["core/main"] }, },
            }"#
            .to_string(),
        );
        let mut warnings = Vec::new();
        let ts = load_tsconfig(&files, "tsconfig.json", &mut warnings).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(ts.base_url.as_deref(), Some("src"));
        let r = ModuleResolver {
            ts: Some(ts),
            python_roots: vec![],
            go_modules: vec![],
        };
        let sources = ["src/lib/money.ts", "src/core/main.ts", "src/util.ts"];
        let exists = exists_in(&sources);
        let resolve = |spec| {
            r.resolve_ts("src/a/b.ts", spec, &exists)
                .and_then(|m| m.file)
        };
        assert_eq!(resolve("@lib/money").as_deref(), Some("src/lib/money.ts"));
        assert_eq!(resolve("@core").as_deref(), Some("src/core/main.ts"));
        assert_eq!(resolve("util").as_deref(), Some("src/util.ts"));
        assert_eq!(resolve("react"), None);
    }

    #[test]
    fn python_modules() {
        let files = [
            "app/__init__.py",
            "app/pricing.py",
            "app/api/routes.py",
            "src/lib/core.py",
        ];
        let exists = exists_in(&files);
        let has_dir = |d: &str| files.iter().any(|f| f.starts_with(&format!("{d}/")));
        let r = ModuleResolver {
            ts: None,
            python_roots: vec![String::new(), "src".to_string()],
            go_modules: vec![],
        };
        let resolve = |from, m| r.resolve_py(from, m, &exists, &has_dir);
        assert_eq!(
            resolve("app/api/routes.py", "..pricing")
                .and_then(|m| m.file)
                .as_deref(),
            Some("app/pricing.py")
        );
        let package = resolve("main.py", "app").unwrap();
        assert_eq!(package.file.as_deref(), Some("app/__init__.py"));
        assert_eq!(package.package_dir.as_deref(), Some("app"));
        // Namespace package: directory without `__init__.py`.
        let ns = resolve("app/pricing.py", ".api").unwrap();
        assert_eq!(
            (ns.file, ns.package_dir.as_deref()),
            (None, Some("app/api"))
        );
        assert_eq!(
            resolve("x.py", "lib.core").and_then(|m| m.file).as_deref(),
            Some("src/lib/core.py")
        );
        assert_eq!(resolve("x.py", "requests"), None);
    }

    #[test]
    fn jsonc_keeps_strings() {
        let text = r#"{"a": "http://x//y", "b": [1, 2,], /* c */ }"#;
        let v: Value = serde_json::from_str(&strip_jsonc(text)).unwrap();
        assert_eq!(v["a"], "http://x//y");
        assert_eq!(v["b"].as_array().unwrap().len(), 2);
    }
}
