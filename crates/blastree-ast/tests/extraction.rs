//! Definitions, exports, signatures, references and entry point hints
//! (SPEC §5.2, §5.3, §7.6).

use blastree_ast::{
    EntryPointKind, ImportedName, LanguageId, ParamKind, ParseOptions, ParsedFile, ReferenceKind,
    SemanticRole, SymbolDef, parse_source,
};

fn parse_at(path: &str, language: LanguageId, source: &str) -> ParsedFile {
    parse_source(path, language, source, &ParseOptions::default()).expect("parse failed")
}

fn parse(language: LanguageId, source: &str) -> ParsedFile {
    parse_at("src/test", language, source)
}

fn def<'a>(file: &'a ParsedFile, qualified_name: &str) -> &'a SymbolDef {
    file.definitions
        .iter()
        .find(|d| d.qualified_name == qualified_name)
        .unwrap_or_else(|| {
            let names: Vec<_> = file.definitions.iter().map(|d| &d.qualified_name).collect();
            panic!("definition `{qualified_name}` not found; have {names:?}")
        })
}

fn def_names(file: &ParsedFile) -> Vec<&str> {
    file.definitions
        .iter()
        .map(|d| d.qualified_name.as_str())
        .collect()
}

fn exported(file: &ParsedFile) -> Vec<&str> {
    file.definitions
        .iter()
        .filter(|d| d.is_exported)
        .map(|d| d.qualified_name.as_str())
        .collect()
}

/// True if `from` has a reference to `target` matching `kind`.
fn has_ref(
    file: &ParsedFile,
    from: &str,
    target: &str,
    kind: impl Fn(&ReferenceKind) -> bool,
) -> bool {
    file.references
        .iter()
        .any(|r| r.from_symbol == from && r.target == target && kind(&r.kind))
}

fn assert_ref(file: &ParsedFile, from: &str, target: &str, kind: impl Fn(&ReferenceKind) -> bool) {
    assert!(
        has_ref(file, from, target, kind),
        "no matching reference {from} -> {target}; have:\n{:#?}",
        file.references
            .iter()
            .map(|r| (&r.from_symbol, &r.target, &r.kind))
            .collect::<Vec<_>>()
    );
}

fn is_call(k: &ReferenceKind) -> bool {
    matches!(k, ReferenceKind::Call { .. })
}

// ---------------------------------------------------------------- TS / JS

const TS_DEFS: &str = r#"
export function calculateTotal(items: Item[], taxRate = 0.18): number { return 0; }
export const formatPrice = (value: number, currency?: string): string => `${value}`;
const helper = function () {};
export async function* stream(...chunks: string[]) {}
export default class PriceCalc extends Base implements Calc {
  rate = 1;
  apply = (x: number) => x * this.rate;
  compute(a: number): number { return a; }
  private secret() {}
  #hidden() {}
}
export interface Calc { compute(a: number): number; }
export type Money = number;
export enum Currency { Usd, Eur }
function outer() { function inner() {} }
export function overloaded(a: string): string;
export function overloaded(a: number): number;
export function overloaded(a: any): any { return a; }
function local() {}
export { local as publicLocal };
"#;

#[test]
fn typescript_definitions() {
    let file = parse(LanguageId::TypeScript, TS_DEFS);
    let names = def_names(&file);
    for expected in [
        "calculateTotal",
        "formatPrice",
        "helper",
        "stream",
        "PriceCalc",
        "PriceCalc.apply",
        "PriceCalc.compute",
        "PriceCalc.secret",
        "Calc",
        "Money",
        "Currency",
        "outer",
        "outer.inner",
        "overloaded",
        "local",
    ] {
        assert!(names.contains(&expected), "missing {expected}: {names:?}");
    }
    // A field with a non-function value is not a definition.
    assert!(!names.contains(&"PriceCalc.rate"), "{names:?}");
    // Overload signatures merge into one symbol.
    assert_eq!(names.iter().filter(|n| **n == "overloaded").count(), 1);
    assert!(!names.iter().any(|n| n.starts_with("overloaded#")));

    assert_eq!(def(&file, "PriceCalc").role, SemanticRole::ClassOrStructDef);
    assert_eq!(
        def(&file, "PriceCalc.compute").role,
        SemanticRole::MethodDef
    );
    assert_eq!(def(&file, "Calc").role, SemanticRole::InterfaceOrTraitDef);
    assert_eq!(def(&file, "Money").role, SemanticRole::TypeAliasDef);
    assert_eq!(def(&file, "calculateTotal").role, SemanticRole::FunctionDef);
    assert_eq!(def(&file, "formatPrice").role, SemanticRole::FunctionDef);
}

#[test]
fn typescript_exports() {
    let file = parse(LanguageId::TypeScript, TS_DEFS);
    let exported = exported(&file);
    for name in [
        "calculateTotal",
        "formatPrice",
        "stream",
        "PriceCalc",
        "PriceCalc.apply",
        "PriceCalc.compute",
        "Calc",
        "Money",
        "Currency",
        "overloaded",
        "local",
    ] {
        assert!(
            exported.contains(&name),
            "{name} not exported: {exported:?}"
        );
    }
    for name in ["helper", "outer", "outer.inner", "PriceCalc.secret"] {
        assert!(!exported.contains(&name), "{name} wrongly exported");
    }
    assert!(
        def(&file, "PriceCalc")
            .export_names
            .contains(&"default".to_string())
    );
    assert_eq!(def(&file, "local").export_names, ["publicLocal"]);
}

#[test]
fn typescript_signatures() {
    let file = parse(LanguageId::TypeScript, TS_DEFS);
    let sig = def(&file, "calculateTotal").signature.clone().unwrap();
    assert_eq!(sig.params.len(), 2);
    assert_eq!(sig.params[0].name, "items");
    assert!(!sig.params[0].optional);
    assert_eq!(sig.params[0].type_text.as_deref(), Some("Item[]"));
    assert_eq!(sig.params[1].name, "taxRate");
    assert!(sig.params[1].optional);
    assert_eq!(sig.return_type.as_deref(), Some("number"));
    assert!(!sig.is_async);

    let sig = def(&file, "formatPrice").signature.clone().unwrap();
    assert!(sig.params[1].optional, "`currency?` is optional");
    assert_eq!(sig.return_type.as_deref(), Some("string"));

    let sig = def(&file, "stream").signature.clone().unwrap();
    assert!(sig.is_async && sig.is_generator);
    assert_eq!(sig.params[0].kind, ParamKind::Rest);
    assert_eq!(sig.params[0].name, "chunks");

    // The implementation signature of an overload set is used.
    let sig = def(&file, "overloaded").signature.clone().unwrap();
    assert_eq!(sig.params[0].type_text.as_deref(), Some("any"));
}

#[test]
fn typescript_formatting_does_not_change_signatures() {
    let a = parse(
        LanguageId::TypeScript,
        "export function f(a: Array<string>, b?: { x: number }): Promise<void> {}",
    );
    let b = parse(
        LanguageId::TypeScript,
        "export function f(\n  a: Array< string >,\n  b?: {x:number},\n): Promise<void> {}",
    );
    assert_eq!(def(&a, "f").signature, def(&b, "f").signature);
}

const TSX_REFS: &str = r#"
import React, { useState as useLocalState } from 'react';
import * as Ui from './ui';
import { PriceTag } from './price-tag';
import './polyfill';
export { formatPrice, default as Calc } from './pricing';
export * from './money';
const lodash = require('lodash');

@Component({ selector: 'cart' })
class CartView extends React.Component implements Renderable {
  @Input() items = [];
  render() {
    const [state] = useLocalState(0);
    const calc = new PriceCalc(state);
    this.items.map(formatItem);
    return <Ui.Panel><PriceTag value={calc.total()} onClick={handleClick} /><div /></Ui.Panel>;
  }
}

function formatItem(item) { return lodash.round(item.price); }
setTimeout(flush, 10);
"#;

#[test]
fn tsx_references() {
    let file = parse(LanguageId::Tsx, TSX_REFS);
    let module = "<module>";

    assert_ref(&file, module, "default", |k| {
        matches!(k, ReferenceKind::Import { module, imported: ImportedName::Default, local }
            if module == "react" && local == "React")
    });
    assert_ref(&file, module, "useState", |k| {
        matches!(k, ReferenceKind::Import { imported: ImportedName::Named(n), local, .. }
            if n == "useState" && local == "useLocalState")
    });
    assert_ref(&file, module, "*", |k| {
        matches!(k, ReferenceKind::Import { module, imported: ImportedName::Namespace, local }
            if module == "./ui" && local == "Ui")
    });
    assert_ref(&file, module, "", |k| {
        matches!(k, ReferenceKind::Import { module, imported: ImportedName::SideEffect, .. }
            if module == "./polyfill")
    });
    assert_ref(&file, module, "formatPrice", |k| {
        matches!(k, ReferenceKind::ReExport { module, exported, .. }
            if module == "./pricing" && exported == "formatPrice")
    });
    assert_ref(&file, module, "default", |k| {
        matches!(k, ReferenceKind::ReExport { exported, imported: ImportedName::Default, .. }
            if exported == "Calc")
    });
    assert_ref(&file, module, "*", |k| {
        matches!(k, ReferenceKind::ReExport { module, imported: ImportedName::Namespace, .. }
            if module == "./money")
    });
    assert_ref(&file, module, "*", |k| {
        matches!(k, ReferenceKind::Import { module, imported: ImportedName::Namespace, local }
            if module == "lodash" && local == "lodash")
    });

    // Decorators, extends and implements belong to the class.
    assert_ref(&file, "CartView", "Component", |k| {
        matches!(k, ReferenceKind::Decorator { qualifier: None })
    });
    assert_ref(&file, "CartView", "Component", |k| {
        matches!(k, ReferenceKind::Extends)
    });
    assert_ref(&file, "CartView", "Renderable", |k| {
        matches!(k, ReferenceKind::Extends)
    });

    let render = "CartView.render";
    assert_ref(&file, render, "useLocalState", is_call);
    assert_ref(&file, render, "PriceCalc", |k| {
        matches!(k, ReferenceKind::New { qualifier: None })
    });
    assert_ref(&file, render, "PriceTag", |k| {
        matches!(k, ReferenceKind::JsxElement { qualifier: None })
    });
    assert_ref(
        &file,
        render,
        "Panel",
        |k| matches!(k, ReferenceKind::JsxElement { qualifier: Some(q) } if q == "Ui"),
    );
    assert_ref(
        &file,
        render,
        "total",
        |k| matches!(k, ReferenceKind::Call { qualifier: Some(q) } if q == "calc"),
    );
    // Callbacks are value references.
    assert_ref(&file, render, "formatItem", |k| {
        matches!(k, ReferenceKind::ValueRef)
    });
    assert_ref(&file, render, "handleClick", |k| {
        matches!(k, ReferenceKind::ValueRef)
    });
    assert_ref(&file, module, "flush", |k| {
        matches!(k, ReferenceKind::ValueRef)
    });
    assert_ref(
        &file,
        "formatItem",
        "round",
        |k| matches!(k, ReferenceKind::Call { qualifier: Some(q) } if q == "lodash"),
    );
    // Intrinsic elements are not references.
    assert!(!has_ref(&file, render, "div", |_| true));
}

fn is_type_ref(k: &ReferenceKind) -> bool {
    matches!(k, ReferenceKind::TypeRef { qualifier: None })
}

const TS_TYPE_REFS: &str = r#"
import * as T from "./types";
export function total(order: Order, extra?: Fee): Money { return 0 as Money; }
export const view = (cart: Cart<Item>) => cart as unknown as Snapshot;
export interface Line extends Base<Price> { item: Item; meta: T.Meta; deep: T.ns.Deep }
export type Pair = [Left, Right] | Record<string, Value>;
export class Shop implements Store<Product> {
  cache = new Map<string, Entry>();
  get(): Product | undefined { return undefined; }
}
const config: Config = load();
export function first<Item>(items: Item[]): Item { return items[0]; }
export type Keys<V> = { [Key in keyof V]: V[Key] };
export type Unwrap<P> = P extends Promise<infer Inner> ? Inner : Fallback;
export class Box<Content> { value!: Content; set(v: Content): Content { return v; } }
"#;

#[test]
fn typescript_type_references() {
    let file = parse(LanguageId::TypeScript, TS_TYPE_REFS);
    for target in ["Order", "Fee", "Money"] {
        assert_ref(&file, "total", target, is_type_ref);
    }
    for target in ["Cart", "Item", "Snapshot"] {
        assert_ref(&file, "view", target, is_type_ref);
    }
    for target in ["Price", "Item"] {
        assert_ref(&file, "Line", target, is_type_ref);
    }
    assert_ref(
        &file,
        "Line",
        "Meta",
        |k| matches!(k, ReferenceKind::TypeRef { qualifier: Some(q) } if q == "T"),
    );
    assert_ref(
        &file,
        "Line",
        "Deep",
        |k| matches!(k, ReferenceKind::TypeRef { qualifier: Some(q) } if q == "T.ns"),
    );
    for target in ["Left", "Right", "Record", "Value"] {
        assert_ref(&file, "Pair", target, is_type_ref);
    }
    for target in ["Product", "Entry"] {
        assert_ref(&file, "Shop", target, is_type_ref);
    }
    // `new Map<...>()` constructs a value: `Map` is a `New` reference.
    assert_ref(&file, "Shop", "Map", |k| {
        matches!(k, ReferenceKind::New { qualifier: None })
    });
    assert_ref(&file, "Shop.get", "Product", is_type_ref);
    assert_ref(&file, "<module>", "Config", is_type_ref);
    assert_ref(&file, "Unwrap", "Promise", is_type_ref);
    assert_ref(&file, "Unwrap", "Fallback", is_type_ref);

    // The head of an `extends`/`implements` clause is an `Extends`
    // reference, not a type reference as well.
    assert_ref(&file, "Line", "Base", |k| {
        matches!(k, ReferenceKind::Extends)
    });
    assert_ref(&file, "Shop", "Store", |k| {
        matches!(k, ReferenceKind::Extends)
    });
    assert!(!has_ref(&file, "Line", "Base", is_type_ref));
    assert!(!has_ref(&file, "Shop", "Store", is_type_ref));
    // Declared names, type parameters, mapped and inferred names are not
    // references; neither is the name part of `T.Meta`.
    for (from, target) in [
        ("Line", "Line"),
        ("Pair", "Pair"),
        ("first", "Item"),
        ("Keys", "Key"),
        ("Keys", "V"),
        ("Unwrap", "Inner"),
        ("Unwrap", "P"),
        ("Box", "Content"),
        ("Box.set", "Content"),
    ] {
        assert!(
            !has_ref(&file, from, target, is_type_ref),
            "{from} -> {target} should not be a type reference"
        );
    }
    assert!(!has_ref(&file, "Line", "Meta", is_type_ref));
    // Built-in types are keywords (`predefined_type`), not names.
    assert!(!has_ref(&file, "total", "number", |_| true));
    assert!(!has_ref(&file, "Pair", "string", |_| true));
}

#[test]
fn javascript_commonjs_and_arrow_shapes() {
    let source = r#"
const { parse } = require('./parser');
function run(input) { return parse(input).map(x => x * 2); }
const shout = s => s.toUpperCase();
module.exports = { run };
exports.shout = shout;
"#;
    let file = parse(LanguageId::JavaScript, source);
    let names = def_names(&file);
    assert!(
        names.contains(&"run") && names.contains(&"shout"),
        "{names:?}"
    );
    let exported = exported(&file);
    assert!(exported.contains(&"run"), "{exported:?}");
    assert!(exported.contains(&"shout"), "{exported:?}");
    assert_ref(&file, "run", "parse", is_call);
    let sig = def(&file, "shout").signature.clone().unwrap();
    assert_eq!(sig.params.len(), 1);
    assert_eq!(sig.params[0].name, "s");
}

#[test]
fn anonymous_default_export() {
    let file = parse(
        LanguageId::TypeScript,
        "export default function () { return helper(); }\nfunction helper() {}",
    );
    let d = file
        .definitions
        .iter()
        .find(|d| d.export_names.contains(&"default".to_string()))
        .unwrap_or_else(|| panic!("no default export: {:?}", def_names(&file)));
    assert!(d.is_exported);
    assert_ref(&file, &d.qualified_name, "helper", is_call);
}

#[test]
fn ecmascript_entry_points() {
    let source = r#"
import { listUsers } from './users';
const app = express();
app.get('/users', listUsers);
router.post("/orders", async (req, res) => {});
cron.schedule('0 * * * *', cleanup);
"#;
    let file = parse(LanguageId::TypeScript, source);
    let kinds: Vec<_> = file
        .entry_points
        .iter()
        .map(|e| (e.kind, e.symbol.as_str()))
        .collect();
    assert!(
        kinds.contains(&(EntryPointKind::HttpRoute, "listUsers")),
        "{kinds:?}"
    );
    assert!(
        kinds.contains(&(EntryPointKind::ScheduledJob, "cleanup")),
        "{kinds:?}"
    );
    assert!(
        file.entry_points
            .iter()
            .any(|e| e.kind == EntryPointKind::HttpRoute && e.line == 5),
        "{:?}",
        file.entry_points
    );

    let next = parse_at(
        "app/api/users/route.ts",
        LanguageId::TypeScript,
        "export async function GET() {}\nexport function helper() {}",
    );
    let kinds: Vec<_> = next
        .entry_points
        .iter()
        .map(|e| (e.kind, e.symbol.as_str()))
        .collect();
    assert_eq!(kinds, [(EntryPointKind::HttpRoute, "GET")]);

    let pages = parse_at(
        "pages/api/hello.js",
        LanguageId::JavaScript,
        "export default function handler(req, res) {}",
    );
    assert!(
        pages
            .entry_points
            .iter()
            .any(|e| e.kind == EntryPointKind::HttpRoute && e.symbol == "handler"),
        "{:?}",
        pages.entry_points
    );
}

// ---------------------------------------------------------------- Python

const PY: &str = r#"
"""Pricing module."""
import os.path
import json as j
from .money import Money, round_half as rh
from ..core import *
from typing import Optional

__all__ = ["calculate_total", "PriceCalc"]
__all__ += ["stream"]

def calculate_total(items, tax_rate=0.18, *, currency: str = "USD") -> float:
    """Docs."""
    return rh(sum(i.price for i in items) * (1 + tax_rate))

async def stream(a, b, /, c, *args, d, **kwargs):
    yield a

def _private():
    return j.dumps({})

def not_listed():
    pass

class PriceCalc(Base, metaclass=Meta):
    def __init__(self, rate):
        self.rate = rate

    @staticmethod
    def apply(x):
        return Money(x)

    def _internal(self):
        def nested():
            pass
        return os.path.join("a", "b")

@app.get("/prices")
def list_prices():
    return [calculate_total([])]

@shared_task
def nightly():
    pass

def main():
    PriceCalc(1).apply(2)

if __name__ == "__main__":
    main()
"#;

#[test]
fn python_definitions_and_exports() {
    let file = parse(LanguageId::Python, PY);
    let names = def_names(&file);
    for expected in [
        "calculate_total",
        "stream",
        "_private",
        "not_listed",
        "PriceCalc",
        "PriceCalc.__init__",
        "PriceCalc.apply",
        "PriceCalc._internal",
        "PriceCalc._internal.nested",
        "list_prices",
        "nightly",
        "main",
    ] {
        assert!(names.contains(&expected), "missing {expected}: {names:?}");
    }
    assert_eq!(def(&file, "PriceCalc.apply").role, SemanticRole::MethodDef);
    assert_eq!(def(&file, "PriceCalc").role, SemanticRole::ClassOrStructDef);
    // The decorated definition owns its decorators.
    let apply = def(&file, "PriceCalc.apply");
    assert!(file.arena.text(apply.node).starts_with("@staticmethod"));

    // `__all__` (including `+=`) decides what is exported.
    let exported = exported(&file);
    for name in [
        "calculate_total",
        "stream",
        "PriceCalc",
        "PriceCalc.__init__",
        "PriceCalc.apply",
    ] {
        assert!(
            exported.contains(&name),
            "{name} not exported: {exported:?}"
        );
    }
    for name in ["_private", "not_listed", "PriceCalc._internal", "main"] {
        assert!(!exported.contains(&name), "{name} wrongly exported");
    }
}

#[test]
fn python_exports_without_all() {
    let file = parse(
        LanguageId::Python,
        "def public():\n    pass\n\ndef _hidden():\n    pass\n\nclass _Impl:\n    def run(self):\n        pass\n",
    );
    assert_eq!(exported(&file), ["public"]);
}

#[test]
fn python_signatures() {
    let file = parse(LanguageId::Python, PY);
    let sig = def(&file, "calculate_total").signature.clone().unwrap();
    let shape: Vec<_> = sig
        .params
        .iter()
        .map(|p| (p.name.as_str(), p.kind, p.optional))
        .collect();
    assert_eq!(
        shape,
        [
            ("items", ParamKind::Positional, false),
            ("tax_rate", ParamKind::Positional, true),
            ("currency", ParamKind::KeywordOnly, true),
        ]
    );
    assert_eq!(sig.params[2].type_text.as_deref(), Some("str"));
    assert_eq!(sig.return_type.as_deref(), Some("float"));

    let sig = def(&file, "stream").signature.clone().unwrap();
    assert!(sig.is_async && sig.is_generator);
    let shape: Vec<_> = sig
        .params
        .iter()
        .map(|p| (p.name.as_str(), p.kind))
        .collect();
    assert_eq!(
        shape,
        [
            ("a", ParamKind::PositionalOnly),
            ("b", ParamKind::PositionalOnly),
            ("c", ParamKind::Positional),
            ("args", ParamKind::Rest),
            ("d", ParamKind::KeywordOnly),
            ("kwargs", ParamKind::KeywordRest),
        ]
    );
    // A yield inside a nested function does not make the outer one a generator.
    let file = parse(
        LanguageId::Python,
        "def outer():\n    def inner():\n        yield 1\n    return inner\n",
    );
    assert!(!def(&file, "outer").signature.clone().unwrap().is_generator);
    assert!(
        def(&file, "outer.inner")
            .signature
            .clone()
            .unwrap()
            .is_generator
    );
}

#[test]
fn python_references() {
    let file = parse(LanguageId::Python, PY);
    let module = "<module>";
    assert_ref(&file, module, "*", |k| {
        matches!(k, ReferenceKind::Import { module, imported: ImportedName::Namespace, local }
            if module == "os.path" && local == "os")
    });
    assert_ref(
        &file,
        module,
        "*",
        |k| matches!(k, ReferenceKind::Import { module, local, .. } if module == "json" && local == "j"),
    );
    assert_ref(&file, module, "round_half", |k| {
        matches!(k, ReferenceKind::Import { module, imported: ImportedName::Named(n), local }
            if module == ".money" && n == "round_half" && local == "rh")
    });
    assert_ref(&file, module, "*", |k| {
        matches!(k, ReferenceKind::Import { module, imported: ImportedName::Namespace, .. }
            if module == "..core")
    });

    assert_ref(&file, "calculate_total", "rh", is_call);
    assert_ref(&file, "calculate_total", "sum", is_call);
    assert_ref(
        &file,
        "_private",
        "dumps",
        |k| matches!(k, ReferenceKind::Call { qualifier: Some(q) } if q == "j"),
    );
    assert_ref(&file, "PriceCalc", "Base", |k| {
        matches!(k, ReferenceKind::Extends)
    });
    assert!(!has_ref(&file, "PriceCalc", "Meta", |k| matches!(
        k,
        ReferenceKind::Extends
    )));
    assert_ref(&file, "PriceCalc.apply", "Money", is_call);
    assert_ref(&file, "PriceCalc.apply", "staticmethod", |k| {
        matches!(k, ReferenceKind::Decorator { qualifier: None })
    });
    assert_ref(
        &file,
        "list_prices",
        "get",
        |k| matches!(k, ReferenceKind::Decorator { qualifier: Some(q) } if q == "app"),
    );
    // The decorator's own call is not also reported as a call.
    assert!(!has_ref(&file, "list_prices", "get", is_call));
    assert_ref(&file, "list_prices", "calculate_total", is_call);
    assert_ref(&file, "main", "apply", is_call);
    assert_ref(&file, module, "main", is_call);
}

const PY_TYPE_REFS: &str = r#"
import models
from typing import Annotated, Optional

def total(order: Order, fee: Optional[Fee] = None) -> Money:
    return 0

def view(cart: models.Cart, items: list["Item"]) -> "models.Snapshot":
    return cart

class Shop(Base):
    owner: Owner
    entries: dict[str, Entry | None]

    def get(self) -> Product:
        return Product()

config: Config = load()
checked: Annotated[int, Field(gt=0)] = 1

def first[Item](items: list[Item]) -> Item:
    return items[0]

class Box[Content]:
    def set(self, v: Content) -> Content:
        return v

type Pair[Left] = tuple[Left, Right]
"#;

#[test]
fn python_type_references() {
    let file = parse(LanguageId::Python, PY_TYPE_REFS);
    for target in ["Order", "Optional", "Fee", "Money"] {
        assert_ref(&file, "total", target, is_type_ref);
    }
    assert_ref(
        &file,
        "view",
        "Cart",
        |k| matches!(k, ReferenceKind::TypeRef { qualifier: Some(q) } if q == "models"),
    );
    // String annotations are forward references.
    assert_ref(&file, "view", "Item", is_type_ref);
    assert_ref(
        &file,
        "view",
        "Snapshot",
        |k| matches!(k, ReferenceKind::TypeRef { qualifier: Some(q) } if q == "models"),
    );
    for target in ["Owner", "Entry"] {
        assert_ref(&file, "Shop", target, is_type_ref);
    }
    assert_ref(&file, "Shop.get", "Product", is_type_ref);
    assert_ref(&file, "<module>", "Config", is_type_ref);
    assert_ref(&file, "<module>", "Annotated", is_type_ref);
    // A `type` statement is module-level code, like any assignment.
    assert_ref(&file, "<module>", "Right", is_type_ref);

    // A base class is `Extends`; a call inside an annotation is a call.
    assert!(!has_ref(&file, "Shop", "Base", is_type_ref));
    assert!(!has_ref(&file, "<module>", "Field", is_type_ref));
    assert_ref(&file, "<module>", "Field", is_call);
    // `Product()` in a body is a call.
    assert_ref(&file, "Shop.get", "Product", is_call);
    // PEP 695 type parameters shadow real types, and are not references.
    for (from, target) in [
        ("first", "Item"),
        ("Box.set", "Content"),
        ("Box", "Content"),
        ("<module>", "Left"),
        ("<module>", "Pair"),
    ] {
        assert!(
            !has_ref(&file, from, target, is_type_ref),
            "{from} -> {target} should not be a type reference"
        );
    }
    // Built-in names are references like any other, but resolve to nothing.
    assert!(!has_ref(&file, "total", "self", |_| true));
}

#[test]
fn python_entry_points() {
    let file = parse(LanguageId::Python, PY);
    let found: Vec<_> = file
        .entry_points
        .iter()
        .map(|e| (e.kind, e.symbol.as_str()))
        .collect();
    for expected in [
        (EntryPointKind::HttpRoute, "list_prices"),
        (EntryPointKind::ScheduledJob, "nightly"),
        (EntryPointKind::Main, "main"),
    ] {
        assert!(found.contains(&expected), "missing {expected:?}: {found:?}");
    }
}

#[test]
fn duplicate_names_are_disambiguated() {
    let file = parse(
        LanguageId::Python,
        "if x:\n    def f():\n        pass\nelse:\n    def f():\n        pass\n",
    );
    assert_eq!(def_names(&file), ["f", "f#2"]);
}

#[test]
fn reports_serialize_to_json() {
    let file = parse(LanguageId::Python, PY);
    let json = serde_json::to_string(&file.references).unwrap();
    assert!(json.contains(r#""type":"import""#), "{json}");
}

const GO: &str = r#"package main

import (
	"fmt"
	"net/http"
	yaml "gopkg.in/yaml.v3"
	_ "embed"
	. "strings"
	"github.com/acme/kit/v2"
)

type Client struct {
	Timeout int
	inner   *http.Client
	Base
	*kit.Logger
}

type Doer interface {
	Do(req *http.Request) (*http.Response, error)
	fmt.Stringer
}

type ID string

type Pair = [2]int

type (
	list[T any] struct{ items []T }
	Handler     func(http.ResponseWriter, *http.Request)
)

func New(timeout int, base Base, opts ...string) (c *Client, err error) {
	c = &Client{Timeout: timeout, Base: base}
	return c, nil
}

func (c *Client) Do(req *http.Request) error {
	defer c.close()
	resp, err := c.inner.Do(req)
	_ = resp
	return fmt.Errorf("wrap: %w", err)
}

func (c Client) close() {}

func (l *list[T]) Len() int { return len(l.items) }

func helper(int, string) {}

func init() {}

func init() {}

func main() {
	http.HandleFunc("/users", listUsers)
	mux.HandleFunc("GET /users/{id}", func(w http.ResponseWriter, r *http.Request) {})
	r.GET("/health", health)
	cache.Get("key", fallback)
	cron.AddFunc("@every 1m", nightly)
	yaml.Unmarshal(nil, New)
	kit.Run(ToUpper("x"))
}
"#;

#[test]
fn go_definitions_and_exports() {
    let file = parse(LanguageId::Go, GO);
    assert_eq!(
        def_names(&file),
        [
            "Client",
            "Doer",
            "ID",
            "Pair",
            "list",
            "Handler",
            "New",
            "Client.Do",
            "Client.close",
            "list.Len",
            "helper",
            "init",
            "init#2",
            "main"
        ]
    );
    assert_eq!(def(&file, "Client").role, SemanticRole::ClassOrStructDef);
    assert_eq!(def(&file, "Doer").role, SemanticRole::InterfaceOrTraitDef);
    assert_eq!(def(&file, "ID").role, SemanticRole::TypeAliasDef);
    assert_eq!(def(&file, "Pair").role, SemanticRole::TypeAliasDef);
    assert_eq!(def(&file, "Handler").role, SemanticRole::TypeAliasDef);
    assert_eq!(def(&file, "Client.Do").role, SemanticRole::MethodDef);
    assert_eq!(def(&file, "Client.Do").name, "Do");
    // Upper-case names are exported; a method also needs an exported
    // receiver type.
    assert_eq!(
        exported(&file),
        [
            "Client",
            "Doer",
            "ID",
            "Pair",
            "Handler",
            "New",
            "Client.Do"
        ]
    );
}

#[test]
fn go_signatures() {
    let file = parse(LanguageId::Go, GO);
    let sig = def(&file, "New").signature.clone().unwrap();
    let shape: Vec<_> = sig
        .params
        .iter()
        .map(|p| (p.name.as_str(), p.kind, p.type_text.as_deref()))
        .collect();
    assert_eq!(
        shape,
        [
            ("timeout", ParamKind::Positional, Some("int")),
            ("base", ParamKind::Positional, Some("Base")),
            ("opts", ParamKind::Rest, Some("string")),
        ]
    );
    assert_eq!(sig.return_type.as_deref(), Some("(*Client, error)"));
    // Result names do not matter: `(c *Client, err error)` is `(*Client, error)`.
    let unnamed = parse(
        LanguageId::Go,
        "package p\n\nfunc New(timeout int, base Base, opts ...string) (*Client, error) {}\n",
    );
    assert_eq!(
        unnamed.definitions[0]
            .signature
            .as_ref()
            .unwrap()
            .return_type_hash,
        sig.return_type_hash
    );
    // Unnamed parameters get an empty name, one per type.
    let helper = def(&file, "helper").signature.clone().unwrap();
    assert_eq!(helper.params.len(), 2);
    assert!(helper.params.iter().all(|p| p.name.is_empty()));
    // No `async` or generators in Go.
    assert!(!sig.is_async && !sig.is_generator);
}

#[test]
fn go_references() {
    let file = parse(LanguageId::Go, GO);
    let imports: Vec<_> = file
        .references
        .iter()
        .filter_map(|r| match &r.kind {
            ReferenceKind::Import {
                module,
                imported,
                local,
            } => Some((module.as_str(), imported.clone(), local.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(
        imports,
        [
            ("fmt", ImportedName::Namespace, "fmt"),
            ("net/http", ImportedName::Namespace, "http"),
            ("gopkg.in/yaml.v3", ImportedName::Namespace, "yaml"),
            ("embed", ImportedName::SideEffect, ""),
            ("strings", ImportedName::Namespace, "*"),
            ("github.com/acme/kit/v2", ImportedName::Namespace, "kit"),
        ]
    );
    let has = |from: &str, target: &str, kind: &ReferenceKind| {
        file.references
            .iter()
            .any(|r| r.from_symbol == from && r.target == target && &r.kind == kind)
    };
    let call = |q: Option<&str>| ReferenceKind::Call {
        qualifier: q.map(Into::into),
    };
    assert!(has("Client.Do", "close", &call(Some("c"))));
    assert!(has("Client.Do", "Do", &call(Some("c.inner"))));
    assert!(has("Client.Do", "Errorf", &call(Some("fmt"))));
    assert!(has("main", "ToUpper", &call(None)));
    assert!(has(
        "New",
        "Client",
        &ReferenceKind::New { qualifier: None }
    ));
    // Embedded fields and interfaces are like base classes.
    assert!(has("Client", "Base", &ReferenceKind::Extends));
    assert!(has("Client", "Logger", &ReferenceKind::Extends));
    assert!(has("Doer", "Stringer", &ReferenceKind::Extends));
    // Functions passed as values.
    assert!(has("main", "listUsers", &ReferenceKind::ValueRef));
    assert!(has("main", "New", &ReferenceKind::ValueRef));
}

const GO_TYPE_REFS: &str = r#"
package shop

import "example.com/shop/models"

type Order struct {
	Base
	*Audit
	Lines   []Line
	Owner   models.Customer
	Total   Money
}

type Store interface {
	Reader
	Get(id ID) (*Order, error)
}

type Alias = models.Legacy

func Checkout(o *Order, fees map[string]Fee) (Receipt, error) {
	r := Receipt{}
	v, _ := any(o).(Stamp)
	_ = v
	items := make([]Item, 0)
	_ = items
	return r, nil
}

func (o *Order) Sum(rate Rate) Money { return 0 }

func Map[K comparable, V any](in map[K]V, f func(V) Result) []V { return nil }

type List[T any] struct{ items []T }

func (l *List[T]) Push(v T, n Count) {}
"#;

#[test]
fn go_type_references() {
    let file = parse_at("shop/shop.go", LanguageId::Go, GO_TYPE_REFS);
    for target in ["Line", "Money"] {
        assert_ref(&file, "Order", target, is_type_ref);
    }
    assert_ref(
        &file,
        "Order",
        "Customer",
        |k| matches!(k, ReferenceKind::TypeRef { qualifier: Some(q) } if q == "models"),
    );
    assert_ref(&file, "Store", "ID", is_type_ref);
    assert_ref(&file, "Store", "Order", is_type_ref);
    assert_ref(
        &file,
        "Alias",
        "Legacy",
        |k| matches!(k, ReferenceKind::TypeRef { qualifier: Some(q) } if q == "models"),
    );
    for target in ["Order", "Fee", "Receipt", "Stamp", "Item"] {
        assert_ref(&file, "Checkout", target, is_type_ref);
    }
    assert_ref(&file, "Order.Sum", "Rate", is_type_ref);
    assert_ref(&file, "Order.Sum", "Money", is_type_ref);
    assert_ref(&file, "Map", "Result", is_type_ref);
    assert_ref(&file, "List.Push", "Count", is_type_ref);

    // `Receipt{}` constructs a value; embedded types are `Extends`.
    assert_ref(&file, "Checkout", "Receipt", |k| {
        matches!(k, ReferenceKind::New { qualifier: None })
    });
    for (from, target) in [("Order", "Base"), ("Order", "Audit"), ("Store", "Reader")] {
        assert_ref(&file, from, target, |k| matches!(k, ReferenceKind::Extends));
        assert!(
            !has_ref(&file, from, target, is_type_ref),
            "{from} -> {target}"
        );
    }
    // Not references: declared names, the receiver's own type, type
    // parameters (including those a generic receiver declares).
    for (from, target) in [
        ("Order", "Order"),
        ("Order.Sum", "Order"),
        ("Map", "K"),
        ("Map", "V"),
        ("List", "T"),
        ("List.Push", "List"),
        ("List.Push", "T"),
    ] {
        assert!(
            !has_ref(&file, from, target, is_type_ref),
            "{from} -> {target} should not be a type reference"
        );
    }
    // The name part of `models.Customer` is not a separate reference.
    assert!(!has_ref(&file, "Order", "Customer", is_type_ref));
}

#[test]
fn go_entry_points() {
    let file = parse(LanguageId::Go, GO);
    let hints: Vec<_> = file
        .entry_points
        .iter()
        .map(|h| (h.kind, h.symbol.as_str()))
        .collect();
    assert_eq!(
        hints,
        [
            (EntryPointKind::Main, "main"),
            (EntryPointKind::HttpRoute, "listUsers"),
            (EntryPointKind::HttpRoute, "main"),
            (EntryPointKind::HttpRoute, "health"),
            (EntryPointKind::ScheduledJob, "nightly"),
        ]
    );
    // `main` is an entry point only in package main.
    let library = parse(LanguageId::Go, "package lib\n\nfunc main() {}\n");
    assert!(library.entry_points.is_empty());
}

const RS: &str = r#"
use std::collections::{BTreeMap as Map, HashMap};
use crate::models::{self, Order};
use super::*;
use log as _;
pub use pricing::price_of as price;
extern crate serde;

/// A client.
#[derive(Debug, Clone)]
pub struct Client<T: Send> {
    pub name: String,
    inner: T,
}

struct Hidden;

pub enum Shape {
    Circle(f64),
}

pub trait Store: Send + Clone {
    fn get(&self, id: u64) -> Option<u8>;
    fn all(&mut self) -> Vec<u8> {
        Vec::new()
    }
}

pub type Res<T> = Result<T, Error>;

impl<T: Send> Client<T> {
    pub fn new(name: &str, inner: T) -> Self {
        Self { name: name.to_string(), inner }
    }

    pub(crate) async fn send(&self, body: &[u8], n: usize) -> Result<(), Error> {
        let order = Order::default();
        helper::run(body, models::total(&order));
        println!("{}", format_body(body));
        (self.handler)(n);
        Ok(())
    }
}

impl Store for Client<u8> {
    fn get(&self, id: u64) -> Option<u8> {
        None
    }
}

impl Store for Hidden {
    fn get(&self, _id: u64) -> Option<u8> {
        Some(1)
    }
}

pub mod api {
    pub fn handler() {}
    fn private() {}
}

mod internal {
    pub fn deep() {}
}

#[macro_export]
macro_rules! square {
    ($x:expr) => {
        $x * $x
    };
}

macro_rules! local {
    () => {};
}

fn format_body(body: &[u8]) -> String {
    let make = Hidden {};
    let f = format_body;
    String::new()
}

#[get("/users")]
async fn list_users() -> String {
    String::new()
}

fn main() {
    let app = Router::new().route("/health", get(health));
}
"#;

#[test]
fn rust_definitions_and_exports() {
    let file = parse_at("src/lib.rs", LanguageId::Rust, RS);
    let names = def_names(&file);
    for expected in [
        "Client",
        "Hidden",
        "Shape",
        "Store",
        "Store.get",
        "Store.all",
        "Res",
        "Client.new",
        "Client.send",
        "Client.get",
        "Hidden.get",
        "api.handler",
        "api.private",
        "internal.deep",
        "square",
        "local",
        "format_body",
        "list_users",
        "main",
    ] {
        assert!(names.contains(&expected), "missing {expected}: {names:?}");
    }
    assert_eq!(def(&file, "Client").role, SemanticRole::ClassOrStructDef);
    assert_eq!(def(&file, "Store").role, SemanticRole::InterfaceOrTraitDef);
    assert_eq!(def(&file, "Store.get").role, SemanticRole::MethodDef);
    assert_eq!(def(&file, "Client.new").role, SemanticRole::MethodDef);
    assert_eq!(def(&file, "Res").role, SemanticRole::TypeAliasDef);
    // The attributed item owns its attributes.
    assert!(
        file.arena
            .text(def(&file, "Client").node)
            .starts_with("#[derive")
    );

    // Only an unrestricted `pub` in public modules exports; trait-impl
    // methods are as visible as their type.
    let exported = exported(&file);
    for name in [
        "Client",
        "Shape",
        "Store",
        "Store.get",
        "Store.all",
        "Res",
        "Client.new",
        "Client.get",
        "api.handler",
        "square",
    ] {
        assert!(
            exported.contains(&name),
            "{name} should be exported: {exported:?}"
        );
    }
    for name in [
        "Hidden",
        "Hidden.get",
        "Client.send",
        "api.private",
        "internal.deep",
        "local",
        "format_body",
        "main",
    ] {
        assert!(!exported.contains(&name), "{name} should not be exported");
    }
}

#[test]
fn rust_signatures() {
    let file = parse(LanguageId::Rust, RS);
    let sig = def(&file, "Client.send").signature.clone().unwrap();
    let shape: Vec<_> = sig
        .params
        .iter()
        .map(|p| (p.name.as_str(), p.kind, p.type_text.as_deref()))
        .collect();
    assert_eq!(
        shape,
        [
            ("self", ParamKind::Positional, Some("&self")),
            ("body", ParamKind::Positional, Some("&[u8]")),
            ("n", ParamKind::Positional, Some("usize")),
        ]
    );
    // Type texts are compact: whitespace only between words.
    assert_eq!(sig.return_type.as_deref(), Some("Result<(),Error>"));
    assert!(sig.is_async);
    assert!(sig.params.iter().all(|p| !p.optional));
    // `mut self` only makes the binding mutable; `&mut self` is a
    // different receiver.
    let a = parse(LanguageId::Rust, "impl T { fn m(mut self) {} }\n");
    let b = parse(LanguageId::Rust, "impl T { fn m(self) {} }\n");
    let receiver = |f: &ParsedFile| f.definitions[0].signature.clone().unwrap().params[0].clone();
    assert_eq!(receiver(&a).type_text, receiver(&b).type_text);
    let c = parse(LanguageId::Rust, "impl T { fn m(&mut self) {} }\n");
    assert_ne!(receiver(&b).type_text, receiver(&c).type_text);
    // Formatting does not change type hashes.
    let d = parse(
        LanguageId::Rust,
        "fn f(a: Vec< u8 >) -> Option<( u8 , u16 )> {}\n",
    );
    let e = parse(
        LanguageId::Rust,
        "fn f(a: Vec<u8>) -> Option<(u8, u16)> {}\n",
    );
    let (sd, se) = (
        d.definitions[0].signature.clone().unwrap(),
        e.definitions[0].signature.clone().unwrap(),
    );
    assert_eq!(sd.params[0].type_hash, se.params[0].type_hash);
    assert_eq!(sd.return_type_hash, se.return_type_hash);
}

#[test]
fn rust_references() {
    let file = parse(LanguageId::Rust, RS);
    let imports: Vec<_> = file
        .references
        .iter()
        .filter_map(|r| match &r.kind {
            ReferenceKind::Import {
                module,
                imported,
                local,
            } => Some((module.as_str(), imported.clone(), local.as_str())),
            ReferenceKind::ReExport {
                module,
                imported,
                exported,
            } => Some((module.as_str(), imported.clone(), exported.as_str())),
            _ => None,
        })
        .collect();
    let named = |n: &str| ImportedName::Named(n.into());
    assert_eq!(
        imports,
        [
            ("std::collections", named("BTreeMap"), "Map"),
            ("std::collections", named("HashMap"), "HashMap"),
            ("crate::models", ImportedName::Namespace, "models"),
            ("crate::models", named("Order"), "Order"),
            ("super", ImportedName::Namespace, "*"),
            ("log", ImportedName::Namespace, ""),
            ("pricing", named("price_of"), "price"),
            ("serde", ImportedName::Namespace, "serde"),
        ]
    );
    assert!(
        file.references
            .iter()
            .any(|r| r.target == "price_of" && matches!(r.kind, ReferenceKind::ReExport { .. }))
    );

    let call = |q: Option<&str>| {
        let q = q.map(String::from);
        move |k: &ReferenceKind| {
            *k == ReferenceKind::Call {
                qualifier: q.clone(),
            }
        }
    };
    assert_ref(&file, "Client.send", "default", call(Some("Order")));
    assert_ref(&file, "Client.send", "run", call(Some("helper")));
    assert_ref(&file, "Client.send", "total", call(Some("models")));
    assert_ref(&file, "Client.send", "println", call(None));
    // A call inside a macro's tokens.
    assert_ref(&file, "Client.send", "format_body", call(None));
    assert_ref(&file, "Client.new", "to_string", call(Some("name")));
    // `#[derive(Debug)]` is not a call.
    assert!(!has_ref(&file, "Client", "Debug", |k| matches!(
        k,
        ReferenceKind::Call { .. }
    )));
    // Struct literals construct; `Self { .. }` names no type.
    assert_ref(&file, "format_body", "Hidden", |k| {
        *k == ReferenceKind::New { qualifier: None }
    });
    assert!(!has_ref(&file, "Client.new", "Self", |_| true));
    // Trait impls and supertraits are like base classes.
    assert_ref(&file, "Client", "Store", |k| *k == ReferenceKind::Extends);
    assert_ref(&file, "Hidden", "Store", |k| *k == ReferenceKind::Extends);
    assert_ref(&file, "Store", "Send", |k| *k == ReferenceKind::Extends);
    assert_ref(&file, "Store", "Clone", |k| *k == ReferenceKind::Extends);
    // A function passed as a value.
    assert_ref(&file, "format_body", "format_body", |k| {
        *k == ReferenceKind::ValueRef
    });
    assert_ref(&file, "main", "health", |k| *k == ReferenceKind::ValueRef);
    // Types used in signatures and bodies; not type parameters, the type
    // being declared or `Self`.
    assert_ref(&file, "Res", "Error", is_type_ref);
    assert_ref(&file, "Client.send", "Error", is_type_ref);
    assert!(!has_ref(&file, "Client", "T", is_type_ref));
    assert!(!has_ref(&file, "Client", "Client", is_type_ref));
    assert!(!has_ref(&file, "Client.new", "Self", is_type_ref));
}

#[test]
fn rust_entry_points() {
    let file = parse(LanguageId::Rust, RS);
    let hints: Vec<_> = file
        .entry_points
        .iter()
        .map(|h| (h.kind, h.symbol.as_str()))
        .collect();
    assert_eq!(
        hints,
        [
            (EntryPointKind::HttpRoute, "list_users"),
            (EntryPointKind::Main, "main"),
            (EntryPointKind::HttpRoute, "health"),
        ]
    );
}
