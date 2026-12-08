//! Development helper: prints the raw tree-sitter tree of a file, including
//! anonymous tokens and field names.
//!
//! Usage: `cargo run -p blastree-ast --example dump_tree -- <file>`

use std::{env, fs, process::ExitCode};

fn main() -> ExitCode {
    let Some(path) = env::args().nth(1) else {
        eprintln!("usage: dump_tree <file>");
        return ExitCode::from(2);
    };
    let source = match fs::read_to_string(&path) {
        Ok(source) => source,
        Err(err) => {
            eprintln!("cannot read {path}: {err}");
            return ExitCode::from(2);
        }
    };
    let language: tree_sitter::Language = match path.rsplit('.').next() {
        Some("ts" | "mts" | "cts") => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
        Some("tsx") => tree_sitter_typescript::LANGUAGE_TSX.into(),
        Some("js" | "jsx" | "mjs" | "cjs") => tree_sitter_javascript::LANGUAGE.into(),
        Some("py" | "pyi") => tree_sitter_python::LANGUAGE.into(),
        Some("go") => tree_sitter_go::LANGUAGE.into(),
        Some("rs") => tree_sitter_rust::LANGUAGE.into(),
        _ => {
            eprintln!("unsupported extension: {path}");
            return ExitCode::from(2);
        }
    };
    let mut parser = tree_sitter::Parser::new();
    parser
        .set_language(&language)
        .expect("grammar ABI mismatch");
    let tree = parser.parse(&source, None).expect("parse failed");
    let mut cursor = tree.walk();
    print_node(&mut cursor, source.as_bytes(), 0);
    ExitCode::SUCCESS
}

fn print_node(cursor: &mut tree_sitter::TreeCursor, source: &[u8], depth: usize) {
    let node = cursor.node();
    let field = cursor
        .field_name()
        .map(|f| format!("{f}: "))
        .unwrap_or_default();
    let kind = if node.is_named() {
        node.kind().to_string()
    } else {
        format!("{:?}", node.kind())
    };
    let text = if node.child_count() == 0 {
        format!("  `{}`", node.utf8_text(source).unwrap_or("?"))
    } else {
        String::new()
    };
    println!(
        "{}{field}{kind} [{}]{text}",
        "  ".repeat(depth),
        node.start_position().row + 1
    );
    if cursor.goto_first_child() {
        loop {
            print_node(cursor, source, depth + 1);
            if !cursor.goto_next_sibling() {
                break;
            }
        }
        cursor.goto_parent();
    }
}
