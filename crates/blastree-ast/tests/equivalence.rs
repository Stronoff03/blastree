//! Equivalent spellings must hash equal; different meanings must not
//! (SPEC §6.2, §12.1). Both directions are tested.

use blastree_ast::{Hash32, LanguageId, ParseOptions, ParsedFile, parse_source};

fn parse(language: LanguageId, source: &str) -> ParsedFile {
    parse_source("test", language, source, &ParseOptions::default()).expect("parse failed")
}

fn root_hash(file: &ParsedFile) -> Hash32 {
    file.arena.node(file.arena.root).subtree_hash
}

fn assert_same(language: LanguageId, a: &str, b: &str) {
    let (fa, fb) = (parse(language, a), parse(language, b));
    assert!(
        root_hash(&fa) == root_hash(&fb),
        "expected EQUAL hashes ({language:?})\n--- a ---\n{a}\n{}\n--- b ---\n{b}\n{}",
        fa.arena.render(),
        fb.arena.render()
    );
}

fn assert_differ(language: LanguageId, a: &str, b: &str) {
    let (fa, fb) = (parse(language, a), parse(language, b));
    assert!(
        root_hash(&fa) != root_hash(&fb),
        "expected DIFFERENT hashes ({language:?})\n--- a ---\n{a}\n--- b ---\n{b}"
    );
}

const ECMA: [LanguageId; 3] = [
    LanguageId::TypeScript,
    LanguageId::Tsx,
    LanguageId::JavaScript,
];

#[test]
fn ecmascript_equivalent_spellings() {
    let pairs = [
        ("const s = 'a';", "const s = \"a\";"),
        (r"const s = 'it\'s';", "const s = \"it's\";"),
        ("x = 0xFF;", "x = 255;"),
        ("x = 2.55e2;", "x = 255;"),
        ("x = 1_000;", "x = 1000;"),
        ("const f = x => x + 1;", "const f = (x) => x + 1;"),
        (
            "const o = { 'a': 1, \"b-c\": 2 };",
            "const o = { a: 1, 'b-c': 2 };",
        ),
        ("y = (a * b) + c;", "y = a * b + c;"),
        ("if ((a)) { f(); }", "if (a) { f(); }"),
        ("function g() { return (x); }", "function g() { return x; }"),
        ("f(a, b,);", "f(a, b);"),
        ("const arr = [1, 2,];", "const arr = [1, 2];"),
        ("const o = { a: 1, };", "const o = { a: 1 };"),
        ("a()\nb()\n", "a(); b();"),
        ("import { b, a } from 'x';", "import { a, b } from \"x\";"),
        ("export { b, a };", "export { a, b };"),
        ("class A { x = 1; y = 2 }", "class A {\n  x = 1\n  y = 2\n}"),
        (
            "// leading comment\nfunction add(a, b) { /* inline */ return a + b; } // trailing",
            "function add(a, b) {\n    return a + b;\n}",
        ),
        // Found with the formatter corpus (SPEC §12.3).
        ("const r = new Router;", "const r = new Router();"),
        ("a();;\nb();", "a();\nb();"),
        ("function f() { a();; }", "function f() { a(); }"),
    ];
    for language in ECMA {
        for (a, b) in pairs {
            assert_same(language, a, b);
        }
    }
}

#[test]
fn typescript_type_spellings() {
    let pairs = [
        ("type R = | A | B;", "type R = A | B;"),
        ("type R = & A & B;", "type R = A & B;"),
        ("let x: | A | B | undefined;", "let x: A | B | undefined;"),
        (
            "type T = { a: string, b: number };",
            "type T = { a: string; b: number };",
        ),
        (
            "type T = {\n  a: string\n  b: number\n};",
            "type T = { a: string; b: number };",
        ),
    ];
    for language in [LanguageId::TypeScript, LanguageId::Tsx] {
        for (a, b) in pairs {
            assert_same(language, a, b);
        }
        assert_differ(language, "type R = A | B;", "type R = A & B;");
        assert_differ(language, "type R = A | B;", "type R = B;");
    }
}

#[test]
fn prettier_style_reformatting_is_invisible() {
    let before = r#"
import {format,parse} from './dates'
export function total(items,taxRate=0.18){
  let sum=0
  for(const item of items){ sum+=item.price*item.qty }
  return {sum:sum,tax:(sum*taxRate),label:'Total: '+format(sum),}
}
"#;
    let after = r#"
import { format, parse } from "./dates";

export function total(items, taxRate = 0.18) {
  let sum = 0;
  for (const item of items) {
    sum += item.price * item.qty;
  }
  return {
    sum: sum,
    tax: sum * taxRate,
    label: "Total: " + format(sum),
  };
}
"#;
    for language in ECMA {
        assert_same(language, before, after);
    }
}

#[test]
fn jsx_whitespace_is_normalized() {
    assert_same(
        LanguageId::Tsx,
        "const el = <div>\n    hello\n  </div>;",
        "const el = <div>hello</div>;",
    );
    assert_same(
        LanguageId::Tsx,
        "const el = (\n  <Box>\n    <Item />\n  </Box>\n);",
        "const el = <Box><Item /></Box>;",
    );
    assert_differ(
        LanguageId::Tsx,
        "const el = <div>hello</div>;",
        "const el = <div>hello world</div>;",
    );
    // Prettier keeps a space at a line break as `{" "}`.
    assert_same(
        LanguageId::Tsx,
        "const el = <p><b>a</b> <i>b</i> of {n}</p>;",
        "const el = (\n  <p>\n    <b>a</b>{\" \"}\n    <i>b</i> of{\" \"}\n    {n}\n  </p>\n);",
    );
    assert_same(
        LanguageId::Tsx,
        "const el = <p>a b</p>;",
        "const el = <p>a{' '}b</p>;",
    );
    assert_differ(
        LanguageId::Tsx,
        "const el = <p><b>a</b> <i>b</i></p>;",
        "const el = <p><b>a</b><i>b</i></p>;",
    );
    assert_differ(
        LanguageId::Tsx,
        "const el = <p>{\" \"}</p>;",
        "const el = <p>{s}</p>;",
    );
}

#[test]
fn ecmascript_different_meanings() {
    let pairs = [
        ("y = new Foo;", "y = new Foo(a);"),
        ("if (a); b();", "if (a) b();"),
        ("y = (a + b) * c;", "y = a + b * c;"),
        ("y = (a?.b).c;", "y = a?.b.c;"),
        ("y = (a?.b)();", "y = a?.b();"),
        ("x = \"1\";", "x = 1;"),
        ("x = 10n;", "x = 10;"),
        ("x = 017;", "x = 17;"),
        ("if (a > b) f();", "if (a >= b) f();"),
        ("f(a, b);", "f(b, a);"),
        ("import a from 'x';", "import { a } from 'x';"),
        ("const s = '\\n';", "const s = 'n';"),
        ("a = b; c = d;", "c = d; a = b;"),
    ];
    for language in ECMA {
        for (a, b) in pairs {
            assert_differ(language, a, b);
        }
    }
}

#[test]
fn python_equivalent_spellings() {
    let pairs = [
        ("s = 'a'", "s = \"a\""),
        ("s = '''a'''", "s = \"a\""),
        (r"s = 'it\'s'", "s = \"it's\""),
        ("n = 0xFF", "n = 255"),
        ("n = 1_000", "n = 1000"),
        ("n = 1e3", "n = 1000.0"),
        (
            "def f():\n    return 1, 2\n",
            "def f():\n    return (1, 2)\n",
        ),
        ("a, b = c\n", "(a, b) = c\n"),
        (
            "def f():\n    \"\"\"Old docs.\"\"\"\n    return 1\n",
            "def f():\n    '''New, longer docs.'''\n    return 1\n",
        ),
        ("\"\"\"Module docs.\"\"\"\nx = 1\n", "x = 1\n"),
        ("f(a, b,)", "f(a, b)"),
        ("x = [1, 2,]", "x = [1, 2]"),
        ("x = (a)", "x = a"),
        ("if (a):\n    pass\n", "if a:\n    pass\n"),
        (r"s = r'\n'", r"s = '\\n'"),
        ("s = u'x'", "s = 'x'"),
        ("s = f'x'", "s = 'x'"),
        ("s = f'{a}'", "s = f\"{a}\""),
        ("from m import b, a", "from m import a, b"),
        ("import os, sys", "import sys, os"),
        ("foo(a,\n    b)  # note\n", "foo(a, b)\n"),
        // Found with the formatter corpus (SPEC §12.3).
        ("class A():\n    pass\n", "class A:\n    pass\n"),
    ];
    for (a, b) in pairs {
        assert_same(LanguageId::Python, a, b);
    }
}

#[test]
fn black_style_reformatting_is_invisible() {
    let before = "def total(items,tax_rate=.18):\n  s=0\n  for i in items: s+=i['price']*i['qty']\n  return {'sum':s,'tax':(s*tax_rate)}\n";
    let after = "def total(items, tax_rate=0.18):\n    s = 0\n    for i in items:\n        s += i[\"price\"] * i[\"qty\"]\n    return {\"sum\": s, \"tax\": s * tax_rate}\n";
    assert_same(LanguageId::Python, before, after);
}

#[test]
fn python_different_meanings() {
    let pairs = [
        ("x = 1", "x = 1.0"),
        ("x = 2", "x = 2j"),
        ("x = b'x'", "x = 'x'"),
        ("x = 1", "x = '1'"),
        (r"x = rb'\n'", r"x = b'\n'"),
        ("y = (a + b) * c", "y = a + b * c"),
        ("def f(a, b):\n    pass\n", "def f(b, a):\n    pass\n"),
        (
            "def f():\n    x = 1\n    'not a docstring'\n",
            "def f():\n    x = 1\n",
        ),
        ("x = (1,)", "x = (1)"),
        ("class A(B):\n    pass\n", "class A:\n    pass\n"),
        ("x = a[1:]", "x = a[:1]"),
    ];
    for (a, b) in pairs {
        assert_differ(LanguageId::Python, a, b);
    }
}

/// SPEC §13 Phase 1 acceptance: the same function written with different
/// indentation, quotes, trailing commas and comments, at different positions
/// in different files, has a bit-identical subtree hash.
#[test]
fn moved_and_reformatted_function_keeps_its_subtree_hash() {
    let file_a = r#"
export const unrelated = 1;

// Applies a discount code.
function applyPromo(cart, code) {
  if (code === 'SAVE10') { return cart.total * 0.9 }
  return cart.total;
}
"#;
    let file_b = r#"
function other() {}
function another() { return 42; }

function applyPromo(
  cart,
  code,
) {
  /* codes are case sensitive */
  if (code === "SAVE10") {
    return (cart.total * 0.9);
  }
  return cart.total
}
"#;
    for language in ECMA {
        let (a, b) = (parse(language, file_a), parse(language, file_b));
        let def_hash = |file: &ParsedFile| {
            let def = file
                .definitions
                .iter()
                .find(|d| d.name == "applyPromo")
                .expect("applyPromo not found");
            file.arena.node(def.node).subtree_hash
        };
        assert_eq!(def_hash(&a), def_hash(&b), "{language:?}");
        assert_ne!(root_hash(&a), root_hash(&b));
    }
}

#[test]
fn comments_and_docstrings_go_to_the_trivia_channel() {
    let file = parse(
        LanguageId::Python,
        "\"\"\"Module.\"\"\"\n# note\ndef f():\n    \"\"\"Doc.\"\"\"\n    return 1\n",
    );
    let kinds: Vec<_> = file.arena.trivia.iter().map(|t| t.kind).collect();
    assert_eq!(
        kinds,
        [
            blastree_ast::TriviaKind::Docstring,
            blastree_ast::TriviaKind::Comment,
            blastree_ast::TriviaKind::Docstring,
        ]
    );
}

#[test]
fn syntax_errors_are_recorded() {
    let file = parse(LanguageId::TypeScript, "function f( { return 1; }");
    assert!(!file.arena.parse_errors.is_empty());
    let clean = parse(LanguageId::TypeScript, "function f() { return 1; }");
    assert!(clean.arena.parse_errors.is_empty());
    assert_eq!(clean.error_percent(), 0);
}

#[test]
fn limits_are_enforced() {
    let options = ParseOptions {
        max_nodes: 10,
        ..ParseOptions::default()
    };
    let result = parse_source(
        "t",
        LanguageId::Python,
        "x = [1, 2, 3, 4, 5, 6, 7, 8]",
        &options,
    );
    assert_eq!(
        result.err(),
        Some(blastree_ast::ParseError::NodeLimit { limit: 10 })
    );
    let deep = format!("x = {}1{}", "[".repeat(50), "]".repeat(50));
    let options = ParseOptions {
        max_depth: 20,
        ..ParseOptions::default()
    };
    assert_eq!(
        parse_source("t", LanguageId::Python, &deep, &options).err(),
        Some(blastree_ast::ParseError::TooDeep { limit: 20 })
    );
}
