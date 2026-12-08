//! File policy and language selection (SPEC §6.1).
//!
//! Only the content-independent defaults live here. Configured exclude globs
//! and `.gitattributes` (`linguist-generated`) are applied by `blastree-git`.

use serde::{Deserialize, Serialize};

use crate::types::LanguageId;

/// Why a changed file is reported as a line-level summary instead of being
/// analyzed on the AST.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NonAstReason {
    UnsupportedLanguage,
    Excluded,
    TooLarge,
    Binary,
    NonUtf8,
    NodeLimit,
    ParseErrors,
}

/// Result of [`classify_file`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileClass {
    Supported(LanguageId),
    NonAst(NonAstReason),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PolicyOptions {
    pub max_file_bytes: usize,
    /// Apply the built-in exclusion list.
    pub default_excludes: bool,
}

impl Default for PolicyOptions {
    fn default() -> Self {
        Self {
            max_file_bytes: 1024 * 1024,
            default_excludes: true,
        }
    }
}

const EXCLUDED_FILE_NAMES: &[&str] = &[
    "package-lock.json",
    "yarn.lock",
    "pnpm-lock.yaml",
    "Cargo.lock",
    "poetry.lock",
    "Pipfile.lock",
    "uv.lock",
    "go.sum",
];

const EXCLUDED_SUFFIXES: &[&str] = &[
    ".min.js",
    ".min.css",
    ".map",
    ".pb.go",
    "_pb2.py",
    "_pb2_grpc.py",
];

const EXCLUDED_DIRS: &[&str] = &[
    "node_modules",
    "dist",
    "build",
    "vendor",
    ".venv",
    "__generated__",
];

/// Grammar for a path, by extension.
pub fn language_for_path(path: &str) -> Option<LanguageId> {
    let file_name = path.rsplit('/').next().unwrap_or(path);
    let extension = file_name.rsplit_once('.')?.1;
    match extension {
        "ts" | "mts" | "cts" => Some(LanguageId::TypeScript),
        "tsx" => Some(LanguageId::Tsx),
        "js" | "jsx" | "mjs" | "cjs" => Some(LanguageId::JavaScript),
        "py" | "pyi" => Some(LanguageId::Python),
        "go" => Some(LanguageId::Go),
        "rs" => Some(LanguageId::Rust),
        _ => None,
    }
}

/// True if the path matches the built-in exclusion list.
pub fn is_default_excluded(path: &str) -> bool {
    let mut components = path.split('/');
    let file_name = components.next_back().unwrap_or(path);
    EXCLUDED_FILE_NAMES.contains(&file_name)
        || EXCLUDED_SUFFIXES.iter().any(|s| file_name.ends_with(s))
        || components.any(|dir| EXCLUDED_DIRS.contains(&dir))
}

/// Decodes file contents as UTF-8, dropping a leading byte order mark.
pub fn decode_source(contents: &[u8]) -> Option<&str> {
    let contents = contents.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(contents);
    std::str::from_utf8(contents).ok()
}

/// Applies the file policy steps 1–6 of SPEC §6.1 in order. `path` must be
/// repository-relative with `/` separators.
pub fn classify_file(path: &str, contents: &[u8], options: &PolicyOptions) -> FileClass {
    if options.default_excludes && is_default_excluded(path) {
        return FileClass::NonAst(NonAstReason::Excluded);
    }
    if contents.len() > options.max_file_bytes {
        return FileClass::NonAst(NonAstReason::TooLarge);
    }
    if contents.iter().take(8000).any(|&b| b == 0) {
        return FileClass::NonAst(NonAstReason::Binary);
    }
    if has_generated_marker(contents) {
        return FileClass::NonAst(NonAstReason::Excluded);
    }
    let Some(language) = language_for_path(path) else {
        return FileClass::NonAst(NonAstReason::UnsupportedLanguage);
    };
    if decode_source(contents).is_none() {
        return FileClass::NonAst(NonAstReason::NonUtf8);
    }
    FileClass::Supported(language)
}

fn has_generated_marker(contents: &[u8]) -> bool {
    contents
        .split(|&b| b == b'\n')
        .take(5)
        .any(|line| line.windows(10).any(|w| w == b"@generated"))
        || has_go_generated_marker(contents)
}

/// How far a Go generated-code marker is looked for: license headers come
/// first.
const GO_HEADER_LINES: usize = 200;

/// Go's convention (`go help generate`): a line `// Code generated ... DO NOT
/// EDIT.` before the package clause. Checked in every file, since only Go
/// files contain it there.
fn has_go_generated_marker(contents: &[u8]) -> bool {
    contents
        .split(|&b| b == b'\n')
        .take(GO_HEADER_LINES)
        .map(|line| line.strip_suffix(b"\r").unwrap_or(line))
        .take_while(|line| !line.starts_with(b"package "))
        .any(|line| line.starts_with(b"// Code generated ") && line.ends_with(b" DO NOT EDIT."))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn classify(path: &str, contents: &str) -> FileClass {
        classify_file(path, contents.as_bytes(), &PolicyOptions::default())
    }

    #[test]
    fn languages_by_extension() {
        assert_eq!(language_for_path("a/b.ts"), Some(LanguageId::TypeScript));
        assert_eq!(
            language_for_path("types.d.ts"),
            Some(LanguageId::TypeScript)
        );
        assert_eq!(language_for_path("App.tsx"), Some(LanguageId::Tsx));
        assert_eq!(language_for_path("x.cjs"), Some(LanguageId::JavaScript));
        assert_eq!(language_for_path("x.jsx"), Some(LanguageId::JavaScript));
        assert_eq!(language_for_path("stub.pyi"), Some(LanguageId::Python));
        assert_eq!(language_for_path("cmd/app/main.go"), Some(LanguageId::Go));
        assert_eq!(language_for_path("README.md"), None);
        assert_eq!(language_for_path("Makefile"), None);
        assert_eq!(language_for_path(".ts/readme"), None);
    }

    #[test]
    fn default_exclusions() {
        assert_eq!(
            classify("package-lock.json", "{}"),
            FileClass::NonAst(NonAstReason::Excluded)
        );
        assert_eq!(
            classify("web/app.min.js", "x"),
            FileClass::NonAst(NonAstReason::Excluded)
        );
        assert_eq!(
            classify("node_modules/x/index.js", "x"),
            FileClass::NonAst(NonAstReason::Excluded)
        );
        assert_eq!(
            classify("src/dist_utils.ts", "x"),
            FileClass::Supported(LanguageId::TypeScript)
        );
    }

    #[test]
    fn generated_marker_in_header_only() {
        assert_eq!(
            classify("a.ts", "// @generated by protoc\nexport const x = 1;"),
            FileClass::NonAst(NonAstReason::Excluded)
        );
        let late = format!("{}// @generated\n", "x;\n".repeat(5));
        assert_eq!(
            classify("a.ts", &late),
            FileClass::Supported(LanguageId::TypeScript)
        );
    }

    #[test]
    fn go_generated_marker_before_the_package_clause() {
        let header = "// Copyright 2026 The Authors.\n// License text.\n\n";
        let generated = "// Code generated by stringer; DO NOT EDIT.\r\n";
        assert_eq!(
            classify("a_string.go", &format!("{header}{generated}\npackage a\n")),
            FileClass::NonAst(NonAstReason::Excluded)
        );
        // After the package clause it is an ordinary comment.
        assert_eq!(
            classify("a.go", &format!("package a\n\n{generated}")),
            FileClass::Supported(LanguageId::Go)
        );
        assert_eq!(
            classify("go.sum", "x"),
            FileClass::NonAst(NonAstReason::Excluded)
        );
    }

    #[test]
    fn size_binary_and_encoding() {
        let options = PolicyOptions {
            max_file_bytes: 4,
            ..PolicyOptions::default()
        };
        assert_eq!(
            classify_file("a.ts", b"12345", &options),
            FileClass::NonAst(NonAstReason::TooLarge)
        );
        assert_eq!(
            classify_file("a.ts", b"a\0b", &PolicyOptions::default()),
            FileClass::NonAst(NonAstReason::Binary)
        );
        assert_eq!(
            classify_file("a.py", b"x = '\xff'", &PolicyOptions::default()),
            FileClass::NonAst(NonAstReason::NonUtf8)
        );
        assert_eq!(
            classify("notes.md", "# hi"),
            FileClass::NonAst(NonAstReason::UnsupportedLanguage)
        );
    }

    #[test]
    fn bom_is_stripped() {
        assert_eq!(decode_source(b"\xEF\xBB\xBFx = 1"), Some("x = 1"));
        assert_eq!(decode_source(b"x = 1"), Some("x = 1"));
    }
}
