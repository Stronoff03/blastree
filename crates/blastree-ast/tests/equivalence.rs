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

/// Wraps statements into a Go function, so each case is a whole file.
fn go_func(body: &str) -> String {
    format!("package p\n\nfunc f() {{\n{body}\n}}\n")
}

#[test]
fn go_equivalent_spellings() {
    let bodies = [
        (r#"s := "a\x62c""#, r#"s := "abc""#),
        (r#"s := "é""#, r#"s := "é""#),
        (r#"s := "\xc3\xa9""#, r#"s := "é""#),
        ("s := `a\"b`", r#"s := "a\"b""#),
        (r"r := '\x61'", "r := 'a'"),
        (r"r := 'a'", "r := 'a'"),
        ("n := 0x1F", "n := 31"),
        ("n := 0o17", "n := 15"),
        ("n := 017", "n := 15"),
        ("n := 0b1_0000", "n := 16"),
        ("n := 1_000", "n := 1000"),
        ("x := 1.5e3", "x := 1500.0"),
        ("x := 0.10", "x := .1"),
        ("c := 1i", "c := 1.0i"),
        ("y := (a * b) + c", "y := a*b + c"),
        ("if (a) {\n\tg()\n}", "if a {\n\tg()\n}"),
        ("g(a, b,\n)", "g(a, b)"),
        ("var t (int)", "var t int"),
        ("a(); b()", "a()\nb()"),
        ("for ;; {\n}", "for {\n}"),
        ("g() // note", "g()"),
        ("var x int", "var (\n\tx int\n)"),
    ];
    for (a, b) in bodies {
        assert_same(LanguageId::Go, &go_func(a), &go_func(b));
    }
    // `gofmt -s` rewrites.
    let simplified = [
        ("x := []T{T{1}, T{2}}", "x := []T{{1}, {2}}"),
        ("x := [...]T{T{1}}", "x := [...]T{{1}}"),
        ("x := [2][]int{[]int{1}}", "x := [2][]int{{1}}"),
        ("x := []*T{&T{1}}", "x := []*T{{1}}"),
        ("x := map[K]V{K{1}: V{2}}", "x := map[K]V{{1}: {2}}"),
        (
            r#"x := map[string][]T{"a": []T{T{1}}}"#,
            r#"x := map[string][]T{"a": {{1}}}"#,
        ),
        ("x := [][]*T{[]*T{&T{}}}", "x := [][]*T{{{}}}"),
        (
            "x := []map[K]V{map[K]V{K{}: V{}}}",
            "x := []map[K]V{{{}: {}}}",
        ),
        ("x := []pkg.T{pkg.T{}}", "x := []pkg.T{{}}"),
        ("x := []T{2: T{}}", "x := []T{2: {}}"),
        ("x := s[a:len(s)]", "x := s[a:]"),
        ("x := s[:len(s)]", "x := s[:]"),
        ("for i, _ := range v {\n}", "for i := range v {\n}"),
        ("for _ = range v {\n}", "for range v {\n}"),
        ("for _, _ = range v {\n}", "for range v {\n}"),
    ];
    for (a, b) in simplified {
        assert_same(LanguageId::Go, &go_func(a), &go_func(b));
    }
    let files = [
        (
            "package p\n\nimport \"fmt\"\n",
            "package p\n\nimport (\n\t\"fmt\"\n)\n",
        ),
        (
            "package p\n\nimport (\n\t\"os\"\n\t\"fmt\"\n)\n",
            "package p\n\nimport (\n\t\"fmt\"\n\t\"os\"\n)\n",
        ),
        (
            "package p\n\nconst a = 1\n",
            "package p\n\nconst (\n\ta = 1\n)\n",
        ),
        (
            "package p\n\ntype T struct{ A, B int }\n",
            "package p\n\ntype T struct {\n\tA, B int\n}\n",
        ),
        (
            "package p\n\nfunc F() (int) { return 0 }\n",
            "package p\n\nfunc F() int { return 0 }\n",
        ),
        (
            "package p\n\ntype I interface{ M() (error) }\n",
            "package p\n\ntype I interface{ M() error }\n",
        ),
    ];
    for (a, b) in files {
        assert_same(LanguageId::Go, a, b);
    }
}

#[test]
fn gofmt_style_reformatting_is_invisible() {
    let before = "package p\nimport \"fmt\"\nfunc Total(items []Item,rate float64)(float64,error){\nvar s float64\nfor _,i:=range items{ s+=i.Price*float64(i.Qty) }\nif s<0 { return 0,fmt.Errorf(\"negative\") }\nreturn s*(1+rate),nil\n}\n";
    let after = "package p\n\nimport \"fmt\"\n\nfunc Total(items []Item, rate float64) (float64, error) {\n\tvar s float64\n\tfor _, i := range items {\n\t\ts += i.Price * float64(i.Qty)\n\t}\n\tif s < 0 {\n\t\treturn 0, fmt.Errorf(\"negative\")\n\t}\n\treturn s * (1 + rate), nil\n}\n";
    assert_same(LanguageId::Go, before, after);
}

#[test]
fn go_different_meanings() {
    let bodies = [
        ("x := 1", "x := 1.0"),
        ("x := 2", "x := 2i"),
        ("x := 97", "x := 'a'"),
        ("x := 1", r#"x := "1""#),
        ("x := 0.1", "x := 0.10000000000000000001"),
        ("y := (a + b) * c", "y := a + b*c"),
        ("x := a[1:]", "x := a[:1]"),
        ("x = 1", "x := 1"),
        ("var x []int", "var x [2]int"),
        ("p := &T{}", "p := T{}"),
        ("go g()", "defer g()"),
        // `gofmt -s` leaves these alone: the types differ, or the syntax
        // does not say what the element type is.
        ("x := []any{T{}}", "x := []any{{}}"),
        ("x := []T{U{}}", "x := []T{{}}"),
        ("x := []*T{T{}}", "x := []*T{{}}"),
        ("x := []T{&T{}}", "x := []T{{}}"),
        ("x := S{T{}}", "x := S{{}}"),
        ("x := map[K]V{V{}: K{}}", "x := map[K]V{{}: {}}"),
        ("x := s[a:len(t)]", "x := s[a:]"),
        ("x := s.f[a:len(s.f)]", "x := s.f[a:]"),
        ("x := s[a:len(s):len(s)]", "x := s[a::len(s)]"),
        ("x := s[a:cap(s)]", "x := s[a:]"),
        ("for _, v := range s {\n}", "for v := range s {\n}"),
        ("for i, _ := range s {\n}", "for _, i := range s {\n}"),
        ("for i := range s {\n}", "for range s {\n}"),
    ];
    for (a, b) in bodies {
        assert_differ(LanguageId::Go, &go_func(a), &go_func(b));
    }
    let files = [
        (
            "package p\n\nfunc F(a int, b string) {}\n",
            "package p\n\nfunc F(b string, a int) {}\n",
        ),
        (
            "package p\n\ntype T struct {\n\tA int `json:\"a\"`\n}\n",
            "package p\n\ntype T struct {\n\tA int `json:\"b\"`\n}\n",
        ),
        (
            "package p\n\nimport \"fmt\"\n",
            "package p\n\nimport _ \"fmt\"\n",
        ),
        ("package p\n\ntype A = B\n", "package p\n\ntype A B\n"),
        (
            "package p\n\nfunc (t T) M() {}\n",
            "package p\n\nfunc (t *T) M() {}\n",
        ),
        (
            "package p\n\nfunc F() (n int) { return }\n",
            "package p\n\nfunc F() int { return }\n",
        ),
        (
            "package p\n\nfunc F(int) {}\n",
            "package p\n\nfunc F() int {}\n",
        ),
    ];
    for (a, b) in files {
        assert_differ(LanguageId::Go, a, b);
    }
}

fn rust_func(body: &str) -> String {
    format!("fn f() {{\n    {body}\n}}\n")
}

#[test]
fn rust_equivalent_spellings() {
    let bodies = [
        (r#"let s = r"a";"#, r#"let s = "a";"#),
        (r##"let s = r#"a"b"#;"##, r#"let s = "a\"b";"#),
        (r#"let s = "\x41\u{42}";"#, r#"let s = "AB";"#),
        ("let s = \"one \\\n        two\";", r#"let s = "one two";"#),
        (r#"let b = br"x";"#, r#"let b = b"x";"#),
        (r"let c = '\u{41}';", "let c = 'A';"),
        (r"let c = b'\x41';", "let c = b'A';"),
        ("let n = 0x1F;", "let n = 31;"),
        ("let n = 0o17;", "let n = 15;"),
        ("let n = 0b1_0000;", "let n = 16;"),
        ("let n = 1_000;", "let n = 1000;"),
        ("let n = 1_u8;", "let n = 1u8;"),
        ("let x = 1.5e3;", "let x = 1500.0;"),
        ("let x = 1.;", "let x = 1.0;"),
        ("let y = (a * b) + c;", "let y = a * b + c;"),
        ("if (a) { g(); }", "if a {\n        g();\n    }"),
        ("g(a, b,);", "g(a, b);"),
        ("let v = vec![1, 2,];", "let v = vec![1, 2];"),
        ("let t = (1, 2,);", "let t = (1, 2);"),
        (
            "match x { 0 => {}, _ => (), }",
            "match x {\n        0 => {}\n        _ => (),\n    }",
        ),
        ("g(); // note", "g();"),
        ("g();;", "g();"),
        ("if a { return 1 }", "if a {\n        return 1;\n    }"),
        ("loop { break }", "loop {\n        break;\n    }"),
        ("let s = S { a: 1, b: 2, };", "let s = S { a: 1, b: 2 };"),
    ];
    for (a, b) in bodies {
        assert_same(LanguageId::Rust, &rust_func(a), &rust_func(b));
    }
    let files = [
        ("use a::{c, b};\n", "use a::{b, c};\n"),
        ("use a::{b,};\n", "use a::{b};\n"),
        ("pub( crate ) fn f() {}\n", "pub(crate) fn f() {}\n"),
        (
            "#[derive(Debug)] struct A;\n",
            "#[derive(Debug)]\nstruct A;\n",
        ),
        ("struct A { x: u8, }\n", "struct A {\n    x: u8\n}\n"),
        ("enum E { A, B, }\n", "enum E {\n    A,\n    B\n}\n"),
        ("/// Docs.\nfn f() {}\n", "/// Other docs.\nfn f() {}\n"),
    ];
    for (a, b) in files {
        assert_same(LanguageId::Rust, a, b);
    }
}

#[test]
fn rustfmt_style_reformatting_is_invisible() {
    let before = "use std::fmt;\npub fn total(items:&[Item],rate:f64)->Result<f64,fmt::Error>{\nlet mut s=0.0;\nfor i in items.iter(){ s+=i.price*(i.qty as f64); }\nif s<0.0 { return Err(fmt::Error) }\nOk(s*(1.0+rate))\n}\n";
    let after = "use std::fmt;\n\npub fn total(items: &[Item], rate: f64) -> Result<f64, fmt::Error> {\n    let mut s = 0.0;\n    for i in items.iter() {\n        s += i.price * (i.qty as f64);\n    }\n    if s < 0.0 {\n        return Err(fmt::Error);\n    }\n    Ok(s * (1.0 + rate))\n}\n";
    assert_same(LanguageId::Rust, before, after);
}

#[test]
fn rust_different_meanings() {
    let bodies = [
        ("let x = 1;", "let x = 1u8;"),
        ("let x = 1;", "let x = 1.0;"),
        ("let x = 1u32;", "let x = 1u64;"),
        ("let x = 'a';", r#"let x = "a";"#),
        ("let x = b'a';", "let x = 'a';"),
        (r#"let x = b"a";"#, r#"let x = "a";"#),
        (r#"let x = c"a";"#, r#"let x = "a";"#),
        ("let y = (a + b) * c;", "let y = a + b * c;"),
        ("let v = vec![(1, 2)];", "let v = vec![[1, 2]];"),
        ("let v = vec![1, 2];", "let v = vec![1; 2];"),
        ("(self.f)();", "self.f();"),
        ("let x = 1;", "let mut x = 1;"),
        ("let x = y?;", "let x = y;"),
        ("let x = &y;", "let x = &mut y;"),
        ("let t = (1,);", "let t = (1);"),
        ("x", "x;"),
    ];
    for (a, b) in bodies {
        assert_differ(LanguageId::Rust, &rust_func(a), &rust_func(b));
    }
    let files = [
        ("pub fn f() {}\n", "pub(crate) fn f() {}\n"),
        ("fn f(a: u8, b: u16) {}\n", "fn f(b: u16, a: u8) {}\n"),
        (
            "impl T { fn m(&self) {} }\n",
            "impl T { fn m(&mut self) {} }\n",
        ),
        (
            "#[derive(Debug)]\nstruct A;\n",
            "#[derive(Clone)]\nstruct A;\n",
        ),
        ("struct A(u8);\n", "struct A { x: u8 }\n"),
        ("use a::b;\n", "pub use a::b;\n"),
        ("async fn f() {}\n", "fn f() {}\n"),
    ];
    for (a, b) in files {
        assert_differ(LanguageId::Rust, a, b);
    }
}
