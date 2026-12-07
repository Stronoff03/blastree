//! Golden snapshot tests over the fixtures in
//! `tests/fixtures/graph/<scenario>/{common,base,head}` (SPEC §12.2).
//!
//! `common` files exist on both sides; `base` and `head` add or override
//! files of one side. Source files are parsed and diffed; other files
//! (`package.json`, `tsconfig.json`) are passed as head project files. To
//! review changed snapshots, run the tests with `INSTA_UPDATE=always` and
//! inspect the `.snap` files.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
    path::{Path, PathBuf},
};

use blastree_ast::{
    FileClass, ParseOptions, ParsedFile, PolicyOptions, classify_file, parse_source,
};
use blastree_diff::{DiffOptions, FilePair, diff_files};
use blastree_graph::{
    BlastRadiusItem, GraphInput, GraphOptions, GraphResult, analyze, build_graph,
};

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/graph")
}

/// Relative path (with `/`) -> contents of every file under `dir`.
fn read_tree(dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
    if !dir.exists() {
        return;
    }
    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        for entry in std::fs::read_dir(&current).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else {
                let key = path
                    .strip_prefix(dir)
                    .unwrap()
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("/");
                out.insert(key, std::fs::read(&path).unwrap());
            }
        }
    }
}

fn side(root: &Path, name: &str) -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    read_tree(&root.join("common"), &mut files);
    read_tree(&root.join(name), &mut files);
    files
}

fn parse(path: &str, bytes: &[u8]) -> Option<ParsedFile> {
    let FileClass::Supported(language) = classify_file(path, bytes, &PolicyOptions::default())
    else {
        return None;
    };
    let source = std::str::from_utf8(bytes).unwrap();
    Some(parse_source(path, language, source, &ParseOptions::default()).unwrap())
}

struct Scenario {
    base: BTreeMap<String, ParsedFile>,
    head: BTreeMap<String, ParsedFile>,
    changed: BTreeSet<String>,
    project_files: BTreeMap<String, String>,
}

fn load(scenario: &str) -> Scenario {
    let root = fixtures_dir().join(scenario);
    let (base_bytes, head_bytes) = (side(&root, "base"), side(&root, "head"));
    let mut project_files = BTreeMap::new();
    let mut head = BTreeMap::new();
    for (path, bytes) in &head_bytes {
        match parse(path, bytes) {
            Some(file) => {
                head.insert(path.clone(), file);
            }
            None => {
                project_files.insert(path.clone(), String::from_utf8(bytes.clone()).unwrap());
            }
        }
    }
    let mut base = BTreeMap::new();
    let mut changed = BTreeSet::new();
    for path in base_bytes.keys().chain(head_bytes.keys()) {
        if base_bytes.get(path) == head_bytes.get(path) {
            continue;
        }
        if let Some(bytes) = base_bytes.get(path)
            && let Some(file) = parse(path, bytes)
        {
            base.insert(path.clone(), file);
        }
        if base.contains_key(path) || head.contains_key(path) {
            changed.insert(path.clone());
        }
    }
    Scenario {
        base,
        head,
        changed,
        project_files,
    }
}

fn run(scenario: &str) -> (GraphResult, String) {
    let s = load(scenario);
    let pairs: Vec<FilePair<'_>> = s
        .changed
        .iter()
        .map(|p| FilePair {
            old: s.base.get(p),
            new: s.head.get(p),
        })
        .collect();
    let diff = diff_files(&pairs, &DiffOptions::default());
    let head: Vec<&ParsedFile> = s.head.values().collect();
    let base: Vec<&ParsedFile> = s.base.values().collect();
    let input = GraphInput {
        head: &head,
        base: &base,
        project_files: &s.project_files,
    };
    let options = GraphOptions::default();
    let graph = build_graph(&input, &options).unwrap();
    let result = analyze(&input, &diff, &options).unwrap();

    let mut out = String::from("--- edges ---\n");
    for e in graph.edges() {
        let ghost = if graph.is_ghost(&e.to) {
            " (ghost)"
        } else {
            ""
        };
        let _ = writeln!(
            out,
            "{} -> {}{ghost} [{}]",
            e.from,
            e.to,
            e.confidence.as_str()
        );
    }
    out.push_str("--- entry points ---\n");
    for (key, kind) in graph.entry_points() {
        let _ = writeln!(out, "{key}: {kind:?}");
    }
    (result, out)
}

fn item(out: &mut String, i: &BlastRadiusItem) {
    let _ = writeln!(
        out,
        "    hop {} {} L{} [{}]{}{} via {}",
        i.hop_distance,
        i.symbol,
        i.line,
        i.confidence.as_str(),
        i.entry_point
            .map_or(String::new(), |k| format!(" entry={k:?}")),
        if i.is_test_file { " test" } else { "" },
        i.call_chain.join(" <- "),
    );
}

fn render(result: &GraphResult, graph: String) -> String {
    let mut out = graph;
    out.push_str("--- changes ---\n");
    for c in &result.changes {
        let _ = writeln!(
            out,
            "{} {} `{}` in {}{} #{}",
            c.category.as_str(),
            c.action.as_str(),
            c.display_symbol(),
            c.file_path,
            c.old_file_path
                .as_deref()
                .map_or(String::new(), |p| format!(" (from {p})")),
            c.id
        );
        for e in &c.evidence {
            let _ = writeln!(
                out,
                "    - {} ({}): {}",
                e.kind.as_str(),
                e.category.as_str(),
                e.detail
            );
        }
    }
    out.push_str("--- blast radius ---\n");
    for b in &result.blast_radius {
        let _ = writeln!(out, "{} #{}", b.changed_symbol, b.change_id);
        out.push_str("  definite:\n");
        for i in &b.definite {
            item(&mut out, i);
        }
        out.push_str("  possible:\n");
        for i in &b.possible {
            item(&mut out, i);
        }
        out.push_str("  dangling:\n");
        for l in &b.dangling_references {
            let _ = writeln!(out, "    {}:{}:{}", l.file_path, l.line, l.col);
        }
    }
    out.push_str("--- risk ---\n");
    for t in &result.risk.breakdown {
        let _ = writeln!(out, "{} x{}: {:+}", t.kind.as_str(), t.count, t.points);
    }
    let _ = writeln!(
        out,
        "score {} ({}); unresolved dynamic calls {}, unresolved imports {}",
        result.risk.score,
        result.risk.band.as_str(),
        result.unresolved_dynamic_calls,
        result.unresolved_imports
    );
    for w in &result.warnings {
        let _ = writeln!(out, "warning: {w}");
    }
    out
}

macro_rules! scenario {
    ($name:ident) => {
        #[test]
        fn $name() {
            let (result, graph) = run(stringify!($name));
            insta::assert_snapshot!(stringify!($name), render(&result, graph));
            // Determinism: a second run gives the same result.
            assert_eq!(run(stringify!($name)).0, result);
        }
    };
}

scenario!(ts_confidence);
scenario!(moved_export);
scenario!(moved_export_reexported);
scenario!(python_package);

scenario!(package_api_ts);
scenario!(package_api_py);
scenario!(go_module);
scenario!(ts_type_refs);
scenario!(py_type_refs);
scenario!(go_type_refs);
scenario!(ts_workspaces);
