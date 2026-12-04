//! WebAssembly bindings for the browser extension (SPEC §10.8): the semantic
//! diff of a pull request's changed files, without a call graph. The extension
//! fetches the files; this module only analyzes what it is given.
//!
//! The interface is JSON in, JSON out, so the JavaScript side needs no
//! generated types: [`analyze`] takes an [`AnalyzeRequest`] and returns the
//! report of `blastree analyze --format json`.

use blastree_ast::PolicyOptions;
use blastree_engine::{FileInput, Settings};
use blastree_report::{RevisionInfo, render_json};
use serde::Deserialize;
use wasm_bindgen::prelude::*;

/// What the extension sends: both revisions and every changed file.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnalyzeRequest {
    pub base: RevisionInfo,
    pub head: RevisionInfo,
    pub files: Vec<RequestFile>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestFile {
    /// `None` for an added file.
    pub old_path: Option<String>,
    /// `None` for a removed file.
    pub new_path: Option<String>,
    /// Contents, for files the extension fetched.
    #[serde(default)]
    pub old: Option<String>,
    #[serde(default)]
    pub new: Option<String>,
    /// Set when the extension did not fetch the file.
    #[serde(default)]
    pub omitted: Option<Omitted>,
    /// Line counts from the GitHub API, used for omitted files.
    #[serde(default)]
    pub lines_added: u32,
    #[serde(default)]
    pub lines_deleted: u32,
}

/// Why a file was not fetched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Omitted {
    /// Not a supported language, or on the built-in exclusion list: reported
    /// like the CLI reports it.
    NotAnalyzable,
    /// Over the extension's file limit: reported as excluded.
    Limit,
}

/// Blastree's version.
#[wasm_bindgen]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

/// Whether a changed file is worth fetching: a supported language and not on
/// the built-in exclusion list.
#[wasm_bindgen]
pub fn analyzable(path: &str) -> bool {
    blastree_engine::analyzable(path, &PolicyOptions::default())
}

/// Analyzes an [`AnalyzeRequest`] given as JSON; returns the JSON report.
#[wasm_bindgen]
pub fn analyze(request: &str) -> Result<String, JsError> {
    analyze_json(request).map_err(|message| JsError::new(&message))
}

/// [`analyze`] without the JavaScript error type, for native tests.
pub fn analyze_json(request: &str) -> Result<String, String> {
    let request: AnalyzeRequest =
        serde_json::from_str(request).map_err(|e| format!("invalid request: {e}"))?;
    let inputs: Vec<FileInput<'_>> = request.files.iter().map(input).collect();
    let report = blastree_engine::analyze(
        &inputs,
        &Settings::default(),
        None,
        request.base,
        request.head,
    )?;
    Ok(render_json(&report))
}

fn input(file: &RequestFile) -> FileInput<'_> {
    let Some(omitted) = file.omitted else {
        return FileInput {
            old_path: file.old_path.clone(),
            new_path: file.new_path.clone(),
            old: file.old.as_deref().map(str::as_bytes),
            new: file.new.as_deref().map(str::as_bytes),
            old_excluded: false,
            new_excluded: false,
            line_counts: None,
        };
    };
    // Empty contents let the file policy name the reason by path alone.
    let empty = |path: &Option<String>| path.as_ref().map(|_| &b""[..]);
    let limit = omitted == Omitted::Limit;
    FileInput {
        old_path: file.old_path.clone(),
        new_path: file.new_path.clone(),
        old: empty(&file.old_path),
        new: empty(&file.new_path),
        old_excluded: limit,
        new_excluded: limit,
        line_counts: Some((file.lines_added, file.lines_deleted)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn run(request: Value) -> Value {
        serde_json::from_str(&analyze_json(&request.to_string()).unwrap()).unwrap()
    }

    fn revisions() -> (Value, Value) {
        (
            json!({ "requested": "main", "sha": "a".repeat(40) }),
            json!({ "requested": "feature", "sha": "b".repeat(40) }),
        )
    }

    #[test]
    fn classifies_a_behavioral_change() {
        let (base, head) = revisions();
        let report = run(json!({
            "base": base,
            "head": head,
            "files": [{
                "old_path": "src/price.ts",
                "new_path": "src/price.ts",
                "old": "export function discount(p: number) {\n  return p > 100 ? p * 0.9 : p;\n}\n",
                "new": "export function discount(p: number) {\n  return p >= 100 ? p * 0.9 : p;\n}\n"
            }]
        }));
        assert_eq!(report["stats"]["files_analyzed"], 1);
        assert_eq!(report["changes"][0]["category"], "behavioral");
        assert_eq!(report["changes"][0]["symbol"], "discount");
        assert_eq!(report["blast_radius"], json!([]));
    }

    #[test]
    fn cosmetic_edits_are_cosmetic() {
        let (base, head) = revisions();
        let report = run(json!({
            "base": base,
            "head": head,
            "files": [{
                "old_path": "a.py",
                "new_path": "a.py",
                "old": "def f(x):\n    return x+1\n",
                "new": "def f(x):\n    # add one\n    return (x + 1)\n"
            }]
        }));
        let categories: Vec<&Value> = report["changes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| &c["category"])
            .collect();
        assert!(
            categories.iter().all(|c| *c == "cosmetic"),
            "{categories:?}"
        );
    }

    #[test]
    fn omitted_files_are_listed_with_api_line_counts() {
        let (base, head) = revisions();
        let report = run(json!({
            "base": base,
            "head": head,
            "files": [
                { "old_path": "README.md", "new_path": "README.md", "omitted": "not_analyzable",
                  "lines_added": 4, "lines_deleted": 2 },
                { "old_path": null, "new_path": "src/big.ts", "omitted": "limit",
                  "lines_added": 10 }
            ]
        }));
        assert_eq!(report["stats"]["files_changed"], 2);
        assert_eq!(report["stats"]["files_analyzed"], 0);
        assert_eq!(report["stats"]["lines_added"], 14);
        assert_eq!(report["non_ast_files"][0]["path"], "README.md");
        assert_eq!(report["non_ast_files"][0]["reason"], "unsupported_language");
        assert_eq!(report["non_ast_files"][1]["reason"], "excluded");
    }

    #[test]
    fn rejects_malformed_requests() {
        let error = analyze_json(r#"{"base": {}}"#).unwrap_err();
        assert!(error.starts_with("invalid request:"), "{error}");
    }

    #[test]
    fn analyzable_matches_the_file_policy() {
        assert!(analyzable("src/App.tsx"));
        assert!(!analyzable("README.md"));
        assert!(!analyzable("node_modules/a/index.js"));
    }
}
