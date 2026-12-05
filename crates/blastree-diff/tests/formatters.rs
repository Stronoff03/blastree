//! The formatter corpus (SPEC §12.3): hand-written sources in
//! `tests/fixtures/formatters/src`, and their real Prettier, Black and gofmt
//! output under two option sets each (regenerated with `scripts/format-corpus.mjs`).
//!
//! Reformatting changes no behavior, so every pair of versions of a file must
//! diff to cosmetic changes only, with no semantic lines.

use std::path::{Path, PathBuf};

use blastree_ast::{
    FileClass, ParseOptions, ParsedFile, PolicyOptions, classify_file, parse_source,
};
use blastree_diff::{ChangeCategory, DiffOptions, FilePair, diff_files};

fn corpus_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/formatters")
}

fn parse(path: &str, source: &str) -> ParsedFile {
    let FileClass::Supported(language) =
        classify_file(path, source.as_bytes(), &PolicyOptions::default())
    else {
        panic!("`{path}` is not a supported source file");
    };
    parse_source(path, language, source, &ParseOptions::default())
        .unwrap_or_else(|e| panic!("`{path}` did not parse: {e:?}"))
}

/// The versions of `file`: the source and each formatter variant.
fn versions(file: &str) -> Vec<(String, String)> {
    let variants: &[&str] = if file.ends_with(".py") {
        &["black-default", "black-narrow"]
    } else if file.ends_with(".go") {
        &["gofmt-default", "gofmt-simplify"]
    } else {
        &["prettier-default", "prettier-compact"]
    };
    std::iter::once("src")
        .chain(variants.iter().copied())
        .map(|dir| {
            let text = std::fs::read_to_string(corpus_dir().join(dir).join(file))
                .unwrap_or_else(|e| panic!("{dir}/{file}: {e}"));
            (dir.to_string(), text)
        })
        .collect()
}

/// Non-cosmetic findings for one pair of versions, one line each.
fn problems(
    file: &str,
    (old_name, old): &(String, String),
    (new_name, new): &(String, String),
) -> Vec<String> {
    let (a, b) = (parse(file, old), parse(file, new));
    let result = diff_files(
        &[FilePair {
            old: Some(&a),
            new: Some(&b),
        }],
        &DiffOptions::default(),
    );
    let pair = format!("{file}: {old_name} -> {new_name}");
    let mut out: Vec<String> = result
        .changes
        .iter()
        .filter(|c| c.category != ChangeCategory::Cosmetic)
        .map(|c| {
            let evidence: Vec<String> = c
                .evidence
                .iter()
                .map(|e| {
                    format!(
                        "{} L{:?}->L{:?} {}",
                        e.kind.as_str(),
                        e.old_line,
                        e.new_line,
                        e.detail
                    )
                })
                .collect();
            format!(
                "{pair}: {} {} `{}`: {} [{}]",
                c.category.as_str(),
                c.action.as_str(),
                c.display_symbol(),
                c.summary,
                evidence.join("; ")
            )
        })
        .collect();
    if result.lines.semantic > 0 {
        out.push(format!("{pair}: {} semantic lines", result.lines.semantic));
    }
    out
}

#[test]
fn reformatting_is_cosmetic() {
    let mut files: Vec<String> = std::fs::read_dir(corpus_dir().join("src"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    files.sort();
    assert!(files.len() >= 10, "the corpus is missing files: {files:?}");

    let mut pairs = 0;
    let mut failures = Vec::new();
    for file in &files {
        let versions = versions(file);
        for (i, old) in versions.iter().enumerate() {
            for new in &versions[i + 1..] {
                pairs += 1;
                failures.extend(problems(file, old, new));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} non-cosmetic findings over {pairs} reformatted pairs:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
