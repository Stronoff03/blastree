//! Golden snapshot tests over the base/head fixtures in
//! `tests/fixtures/diff/<scenario>/{base,head}` (SPEC §12.2).
//!
//! Files are paired by relative path; a file only in `base` is deleted, a
//! file only in `head` is added. To review changed snapshots, run the tests
//! with `INSTA_UPDATE=always` and inspect the `.snap` files.

use std::{
    collections::BTreeMap,
    fmt::Write as _,
    path::{Path, PathBuf},
};

use blastree_ast::{
    FileClass, ParseOptions, ParsedFile, PolicyOptions, classify_file, parse_source,
};
use blastree_diff::{DiffOptions, DiffResult, FilePair, diff_files};

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/diff")
}

/// Relative path (with `/`) -> contents of every file under `dir`.
fn read_tree(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    if !dir.exists() {
        return out;
    }
    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        for entry in std::fs::read_dir(&current).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else {
                let relative = path.strip_prefix(dir).unwrap();
                let key = relative
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("/");
                out.insert(key, std::fs::read(&path).unwrap());
            }
        }
    }
    out
}

fn parse(path: &str, bytes: &[u8]) -> ParsedFile {
    let FileClass::Supported(language) = classify_file(path, bytes, &PolicyOptions::default())
    else {
        panic!("fixture `{path}` is not a supported source file");
    };
    let source = std::str::from_utf8(bytes).unwrap();
    parse_source(path, language, source, &ParseOptions::default()).unwrap()
}

fn run(scenario: &str) -> DiffResult {
    let root = fixtures_dir().join(scenario);
    let base = read_tree(&root.join("base"));
    let head = read_tree(&root.join("head"));
    let paths: Vec<&String> = base
        .keys()
        .chain(head.keys())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    let parsed: Vec<(Option<ParsedFile>, Option<ParsedFile>)> = paths
        .iter()
        .map(|p| {
            (
                base.get(*p).map(|b| parse(p, b)),
                head.get(*p).map(|b| parse(p, b)),
            )
        })
        .collect();
    let pairs: Vec<FilePair<'_>> = parsed
        .iter()
        .map(|(old, new)| FilePair {
            old: old.as_ref(),
            new: new.as_ref(),
        })
        .collect();
    diff_files(&pairs, &DiffOptions::default())
}

fn render(result: &DiffResult) -> String {
    let mut out = String::new();
    for c in &result.changes {
        let span = |r: Option<blastree_diff::LineRange>| {
            r.map_or("-".to_string(), |r| format!("L{}-{}", r.start, r.end))
        };
        let _ = writeln!(
            out,
            "{} {} `{}` in {}{}{} [{} -> {}]{} #{}",
            c.category.as_str(),
            c.action.as_str(),
            c.display_symbol(),
            c.file_path,
            c.old_file_path
                .as_deref()
                .map_or(String::new(), |p| format!(" (from {p})")),
            c.old_symbol
                .as_deref()
                .filter(|_| c.symbol.is_some())
                .map_or(String::new(), |s| format!(" (was `{s}`)")),
            span(c.old_span),
            span(c.new_span),
            if c.is_exported { " exported" } else { "" },
            c.id,
        );
        let _ = writeln!(out, "    {}", c.summary);
        for e in &c.evidence {
            let line = |l: Option<u32>| l.map_or("-".to_string(), |l| l.to_string());
            let _ = writeln!(
                out,
                "    - {} ({}) {} -> {}: {}",
                e.kind.as_str(),
                e.category.as_str(),
                line(e.old_line),
                line(e.new_line),
                e.detail
            );
        }
        if c.evidence_truncated > 0 {
            let _ = writeln!(out, "    - ... {} more", c.evidence_truncated);
        }
    }
    if result.changes.is_empty() {
        out.push_str("(no changes)\n");
    }
    out.push_str("--- lines ---\n");
    for f in &result.files {
        let l = &f.lines;
        let _ = writeln!(
            out,
            "{}: semantic {}, structural {}, cosmetic {}",
            f.file_path, l.semantic, l.structural, l.cosmetic
        );
    }
    let l = &result.lines;
    let _ = writeln!(
        out,
        "total: {} changed, noise {}%",
        l.total(),
        l.noise_ratio_percent()
    );
    out
}

macro_rules! scenario {
    ($name:ident) => {
        #[test]
        fn $name() {
            let result = run(stringify!($name));
            insta::assert_snapshot!(stringify!($name), render(&result));
            // Determinism: a second run gives the same result.
            assert_eq!(run(stringify!($name)), result);
        }
    };
}

scenario!(moved_in_file);
scenario!(line_shift_only);
scenario!(cross_file_move);
scenario!(cross_file_moved_updated);
scenario!(cross_file_moved_local_rename);
scenario!(signatures_ts);
scenario!(signatures_py);
scenario!(condition_and_operators);
scenario!(cosmetic_only);
scenario!(deletions);
scenario!(python_module_level);
scenario!(class_members);
scenario!(definition_scopes);
scenario!(go_api);
scenario!(rust_api);

#[test]
fn identical_inputs_produce_no_changes() {
    let root = fixtures_dir().join("moved_in_file/base/pricing.ts");
    let bytes = std::fs::read(root).unwrap();
    let (a, b) = (parse("pricing.ts", &bytes), parse("pricing.ts", &bytes));
    let result = diff_files(
        &[FilePair {
            old: Some(&a),
            new: Some(&b),
        }],
        &DiffOptions::default(),
    );
    assert!(result.changes.is_empty(), "{}", render(&result));
    assert_eq!(result.lines.total(), 0);
}
