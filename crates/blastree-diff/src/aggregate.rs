//! Aggregation of node actions into symbol-level changes and their
//! classification (SPEC §6.6, §6.7).

use std::collections::{BTreeMap, BTreeSet};

use blastree_ast::{
    AstArena, LanguageId, MODULE_SYMBOL, NodeId, ReferenceKind, SemanticRole, Span, SymbolDef,
    lang::ATTRIBUTED_ITEM,
};

use crate::{
    actions::NodeAction,
    go, grammar,
    model::{
        ChangeCategory, DiffOptions, EditAction, Evidence, EvidenceKind, LineRange, SemanticChange,
    },
    rust, signature,
    tree::{FileView, Loc, Mapping, Sides},
};

/// Parents whose children are statements or members.
const BLOCK_KINDS: [&str; 10] = [
    "statement_block",
    "block",
    "program",
    "module",
    "class_body",
    "switch_case",
    "switch_default",
    // Go: statements sit in a `statement_list` inside a block or case.
    "statement_list",
    "source_file",
    // Rust: the items of a module, `impl` or trait body.
    "declaration_list",
];

/// Line ranges of one side of each file pair, with a level: 1 structural,
/// 2 semantic (SPEC §6.9).
#[derive(Default)]
pub(crate) struct LineMarks {
    pub old: Vec<Vec<(LineRange, u8)>>,
    pub new: Vec<Vec<(LineRange, u8)>>,
}

impl LineMarks {
    fn new(files: usize) -> Self {
        Self {
            old: vec![Vec::new(); files],
            new: vec![Vec::new(); files],
        }
    }

    fn mark(&mut self, old_side: bool, file: u32, range: LineRange, category: ChangeCategory) {
        let level = match category {
            ChangeCategory::Cosmetic => return,
            ChangeCategory::Structural => 1,
            ChangeCategory::Behavioral | ChangeCategory::BreakingApi => 2,
        };
        let side = if old_side {
            &mut self.old
        } else {
            &mut self.new
        };
        side[file as usize].push((range, level));
    }
}

/// Inclusive line range of a span; a span that ends at column 0 does not
/// include its last line.
pub(crate) fn line_range(span: &Span) -> LineRange {
    let end = if span.end_col == 0 && span.end_line > span.start_line {
        span.end_line - 1
    } else {
        span.end_line
    };
    LineRange {
        start: span.start_line,
        end,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Act {
    Deleted,
    Inserted,
    Updated,
    Moved,
}

struct RawEvidence {
    kind: EvidenceKind,
    category: ChangeCategory,
    old: Option<Loc>,
    new: Option<Loc>,
    /// Explicit lines for evidence that is not tied to one node.
    lines: Option<(Option<u32>, Option<u32>)>,
    detail: String,
    act: Act,
    /// Identifier update `(old, new)`, a local rename candidate.
    rename: Option<(String, String)>,
    /// Covered by other evidence: marks its lines but is neither reported
    /// nor counted for the category.
    hidden: bool,
}

#[derive(Debug, Clone, Copy)]
struct DefRef {
    file: u32,
    def: usize,
}

struct Unit {
    old: Option<DefRef>,
    new: Option<DefRef>,
    /// File pair of a `<module>` unit.
    module: Option<u32>,
    evidence: Vec<RawEvidence>,
    own_moved: bool,
}

impl Unit {
    fn empty() -> Self {
        Self {
            old: None,
            new: None,
            module: None,
            evidence: Vec::new(),
            own_moved: false,
        }
    }
}

struct Aggregator<'s, 'a> {
    sides: &'s Sides<'a>,
    map: &'s Mapping,
    units: Vec<Unit>,
    old_unit: Vec<Vec<usize>>,
    new_unit: Vec<Vec<usize>>,
}

pub(crate) fn aggregate(
    sides: &Sides<'_>,
    map: &Mapping,
    actions: &[NodeAction],
    options: &DiffOptions,
) -> (Vec<SemanticChange>, LineMarks) {
    let mut agg = Aggregator::new(sides, map);
    for &action in actions {
        agg.assign(action);
    }
    for index in 0..agg.units.len() {
        agg.apply_local_renames(index);
    }
    let mut marks = LineMarks::new(sides.old.len());
    let mut changes = Vec::new();
    for index in 0..agg.units.len() {
        if let Some(change) = agg.build_change(index, options, &mut marks) {
            changes.push(change);
        }
    }
    (changes, marks)
}

impl<'s, 'a> Aggregator<'s, 'a> {
    fn new(sides: &'s Sides<'a>, map: &'s Mapping) -> Self {
        let files = sides.old.len();
        let mut units: Vec<Unit> = (0..files)
            .map(|i| Unit {
                module: Some(i as u32),
                ..Unit::empty()
            })
            .collect();
        let sizes = |views: &[Option<FileView<'_>>]| -> Vec<Vec<usize>> {
            views
                .iter()
                .map(|v| vec![usize::MAX; v.as_ref().map_or(0, |v| v.defs().len())])
                .collect()
        };
        let mut old_unit = sizes(&sides.old);
        let mut new_unit = sizes(&sides.new);
        for view in sides.old.iter().flatten() {
            for (k, def) in view.defs().iter().enumerate() {
                let node = def.node;
                let partner_of = |node: NodeId| {
                    let p = map.of_old(Loc::new(view.file, node))?;
                    let new_view = sides.new[p.file as usize].as_ref()?;
                    // An item that gained its first attribute is now inside
                    // an attributed item, which is the definition node.
                    let wrapper = new_view
                        .parent(p.node)
                        .filter(|&w| new_view.arena.kind(w) == ATTRIBUTED_ITEM);
                    let &def = new_view
                        .def_at
                        .get(&p.node)
                        .or_else(|| new_view.def_at.get(&wrapper?))?;
                    Some(DefRef { file: p.file, def })
                };
                // An item that lost its last attribute: its item is matched.
                let partner = partner_of(node)
                    .or_else(|| {
                        (view.arena.kind(node) == ATTRIBUTED_ITEM)
                            .then(|| view.arena.children(node).last().copied())
                            .flatten()
                            .and_then(partner_of)
                    })
                    .filter(|p| new_unit[p.file as usize][p.def] == usize::MAX);
                let index = units.len();
                units.push(Unit {
                    old: Some(DefRef {
                        file: view.file,
                        def: k,
                    }),
                    new: partner,
                    ..Unit::empty()
                });
                old_unit[view.file as usize][k] = index;
                if let Some(p) = partner {
                    new_unit[p.file as usize][p.def] = index;
                }
            }
        }
        for view in sides.new.iter().flatten() {
            for (k, slot) in new_unit[view.file as usize].iter_mut().enumerate() {
                if *slot == usize::MAX {
                    *slot = units.len();
                    units.push(Unit {
                        new: Some(DefRef {
                            file: view.file,
                            def: k,
                        }),
                        ..Unit::empty()
                    });
                }
            }
        }
        Self {
            sides,
            map,
            units,
            old_unit,
            new_unit,
        }
    }

    fn old_view(&self, file: u32) -> &'s FileView<'a> {
        self.sides.old_view(file)
    }

    fn new_view(&self, file: u32) -> &'s FileView<'a> {
        self.sides.new_view(file)
    }

    fn unit_of_old(&self, loc: Loc) -> usize {
        match self.old_view(loc.file).owner[loc.node as usize] {
            Some(k) => self.old_unit[loc.file as usize][k],
            None => loc.file as usize,
        }
    }

    fn unit_of_new(&self, loc: Loc) -> usize {
        match self.new_view(loc.file).owner[loc.node as usize] {
            Some(k) => self.new_unit[loc.file as usize][k],
            None => loc.file as usize,
        }
    }

    /// Root node of a unit on one side: the definition node or the file root.
    fn unit_root(&self, unit: usize, old_side: bool, file: u32) -> NodeId {
        let u = &self.units[unit];
        let def = if old_side { u.old } else { u.new };
        match def {
            Some(d) if old_side => self.old_view(d.file).def(d.def).node,
            Some(d) => self.new_view(d.file).def(d.def).node,
            None if old_side => self.old_view(file).arena.root,
            None => self.new_view(file).arena.root,
        }
    }

    fn assign(&mut self, action: NodeAction) {
        match action {
            NodeAction::Deleted(o) => {
                let view = self.old_view(o.file);
                if view.def_at.contains_key(&o.node) || is_definition_wrapper(view, o.node) {
                    return;
                }
                let unit = self.unit_of_old(o);
                let root = self.unit_root(unit, true, o.file);
                let (kind, category) = classify(view, o.node, Act::Deleted, root);
                self.units[unit].evidence.push(RawEvidence {
                    kind,
                    category,
                    old: Some(o),
                    new: None,
                    lines: None,
                    detail: format!("removed `{}`", snippet(view, o.node)),
                    act: Act::Deleted,
                    rename: None,
                    hidden: false,
                });
            }
            NodeAction::Inserted(n) => {
                let view = self.new_view(n.file);
                if view.def_at.contains_key(&n.node) || is_definition_wrapper(view, n.node) {
                    return;
                }
                let unit = self.unit_of_new(n);
                let root = self.unit_root(unit, false, n.file);
                let (kind, category) = classify(view, n.node, Act::Inserted, root);
                self.units[unit].evidence.push(RawEvidence {
                    kind,
                    category,
                    old: None,
                    new: Some(n),
                    lines: None,
                    detail: format!("added `{}`", snippet(view, n.node)),
                    act: Act::Inserted,
                    rename: None,
                    hidden: false,
                });
            }
            NodeAction::Updated(o, n) => {
                let (ov, nv) = (self.old_view(o.file), self.new_view(n.file));
                let (uo, un) = (self.unit_of_old(o), self.unit_of_new(n));
                if self.is_definition_name(uo, true, o) || self.is_definition_name(un, false, n) {
                    // The definition's own name: reported as `Renamed`.
                    return;
                }
                let root = self.unit_root(uo, true, o.file);
                let (kind, category) = classify(ov, o.node, Act::Updated, root);
                let (a, b) = (ov.arena.node(o.node), nv.arena.node(n.node));
                let rename = (a.kind == "identifier" && b.kind == "identifier")
                    .then(|| Some((a.label.clone()?, b.label.clone()?)))
                    .flatten();
                let detail = format!("`{}` -> `{}`", snippet(ov, o.node), snippet(nv, n.node));
                for unit in dedup_units(uo, un) {
                    self.units[unit].evidence.push(RawEvidence {
                        kind,
                        category,
                        old: Some(o),
                        new: Some(n),
                        lines: None,
                        detail: detail.clone(),
                        act: Act::Updated,
                        rename: rename.clone(),
                        hidden: false,
                    });
                }
            }
            NodeAction::Moved(o, n) => {
                let ov = self.old_view(o.file);
                if let Some(&k) = ov.def_at.get(&o.node) {
                    let unit = self.old_unit[o.file as usize][k];
                    let pair = self.units[unit].new;
                    if pair.is_some_and(|d| {
                        d.file == n.file && self.new_view(d.file).def(d.def).node == n.node
                    }) {
                        self.units[unit].own_moved = true;
                        return;
                    }
                }
                // A moved wrapper such as `export function f() {}` moves its
                // definitions.
                let wrapped = wrapped_definitions(ov, o.node);
                if !wrapped.is_empty() {
                    for k in wrapped {
                        let unit = self.old_unit[o.file as usize][k];
                        let inside = self.units[unit].new.is_some_and(|d| {
                            d.file == n.file
                                && self
                                    .new_view(d.file)
                                    .contains(n.node, self.new_view(d.file).def(d.def).node)
                        });
                        if inside {
                            self.units[unit].own_moved = true;
                        }
                    }
                    return;
                }
                // A node moved into an inserted region or out of a deleted
                // one is covered by that region's evidence: it only marks
                // its lines.
                let nv = self.new_view(n.file);
                let parent_matched = |view: &FileView<'_>, loc: Loc, old_side: bool| {
                    view.parent(loc.node).is_none_or(|p| {
                        let ploc = Loc::new(loc.file, p);
                        if old_side {
                            self.map.old_matched(ploc)
                        } else {
                            self.map.new_matched(ploc)
                        }
                    })
                };
                let hidden = !parent_matched(ov, o, true) || !parent_matched(nv, n, false);
                let (uo, un) = (self.unit_of_old(o), self.unit_of_new(n));
                let root = self.unit_root(un, false, n.file);
                let (kind, category) = classify(nv, n.node, Act::Moved, root);
                let detail = format!("moved `{}`", snippet(nv, n.node));
                for unit in dedup_units(uo, un) {
                    self.units[unit].evidence.push(RawEvidence {
                        kind,
                        category,
                        old: Some(o),
                        new: Some(n),
                        lines: None,
                        detail: detail.clone(),
                        act: Act::Moved,
                        rename: None,
                        hidden,
                    });
                }
            }
        }
    }

    /// True if `loc` is the name identifier of its unit's definition.
    fn is_definition_name(&self, unit: usize, old_side: bool, loc: Loc) -> bool {
        let u = &self.units[unit];
        let def = if old_side { u.old } else { u.new };
        let Some(d) = def else {
            return false;
        };
        let view = if old_side {
            self.old_view(d.file)
        } else {
            self.new_view(d.file)
        };
        d.file == loc.file
            && grammar::definition_name_node(view.arena, view.def(d.def).node) == Some(loc.node)
    }

    /// SPEC §6.7 local rename rule: identifier updates that form a consistent
    /// one-to-one renaming of names bound inside the unit become
    /// `LocalRename` (structural).
    fn apply_local_renames(&mut self, unit: usize) {
        let u = &self.units[unit];
        if !u.evidence.iter().any(|e| e.rename.is_some()) {
            return;
        }
        let (view, root) = match (u.old, u.module) {
            (Some(d), _) if u.new.is_some() => {
                let view = self.old_view(d.file);
                (view, view.def(d.def).node)
            }
            (None, Some(file)) => match (
                &self.sides.old[file as usize],
                &self.sides.new[file as usize],
            ) {
                (Some(view), Some(_)) => (view, view.arena.root),
                _ => return,
            },
            _ => return,
        };
        let mut forward: BTreeMap<&str, &str> = BTreeMap::new();
        let mut backward: BTreeMap<&str, &str> = BTreeMap::new();
        for (a, b) in u.evidence.iter().filter_map(|e| e.rename.as_ref()) {
            if *forward.entry(a).or_insert(b) != b || *backward.entry(b).or_insert(a) != a {
                return;
            }
        }
        let mut bound = BTreeSet::new();
        let mut labels = BTreeSet::new();
        for id in view.arena.subtree_range(root) {
            if view.kind(id) != "identifier" {
                continue;
            }
            let Some(label) = view.arena.label(id) else {
                continue;
            };
            labels.insert(label);
            if grammar::is_binding_identifier(view.arena, id) {
                bound.insert(label);
            }
            // An occurrence of a renamed name that kept its name: not a rename.
            if forward.contains_key(label)
                && let Some(p) = self.map.of_old(Loc::new(view.file, id))
                && self.new_view(p.file).arena.label(p.node) == Some(label)
            {
                return;
            }
        }
        if forward
            .iter()
            .any(|(a, b)| !bound.contains(a) || labels.contains(b))
        {
            return;
        }
        for e in &mut self.units[unit].evidence {
            if e.rename.is_some() {
                e.kind = EvidenceKind::LocalRename;
                e.category = ChangeCategory::Structural;
            }
        }
    }

    fn build_change(
        &mut self,
        unit: usize,
        options: &DiffOptions,
        marks: &mut LineMarks,
    ) -> Option<SemanticChange> {
        self.hide_separators(unit);
        let u = &self.units[unit];
        if let Some(file) = u.module {
            return self.module_change(unit, file, options, marks);
        }
        match (u.old, u.new) {
            (Some(o), Some(n)) => self.pair_change(unit, o, n, options, marks),
            (Some(o), None) => self.deleted_change(unit, o, options, marks),
            (None, Some(n)) => self.inserted_change(n, options, marks),
            (None, None) => None,
        }
    }

    /// Hides the separators that Rust keeps in token trees and bounds (`,`
    /// in `derive(Debug, Clone)`, `+` in `Send + Sync`): the evidence of the
    /// item next to them already says what changed.
    fn hide_separators(&mut self, unit: usize) {
        let hide: Vec<bool> = self.units[unit]
            .evidence
            .iter()
            .map(|e| {
                let (loc, view) = match (e.old, e.new) {
                    (Some(l), _) => (l, self.old_view(l.file)),
                    (None, Some(l)) => (l, self.new_view(l.file)),
                    (None, None) => return false,
                };
                let arena = view.arena;
                let node = arena.node(loc.node);
                arena.language == LanguageId::Rust
                    && e.act != Act::Updated
                    && !node.is_named
                    && matches!(node.kind, "," | "+")
                    && node
                        .parent
                        .is_some_and(|p| matches!(arena.kind(p), "token_tree" | "trait_bounds"))
            })
            .collect();
        for (e, hide) in self.units[unit].evidence.iter_mut().zip(hide) {
            e.hidden |= hide;
        }
    }

    fn pair_change(
        &mut self,
        unit: usize,
        o: DefRef,
        n: DefRef,
        options: &DiffOptions,
        marks: &mut LineMarks,
    ) -> Option<SemanticChange> {
        let (ov, nv) = (self.old_view(o.file), self.new_view(n.file));
        let (od, nd) = (ov.def(o.def), nv.def(n.def));
        let mut evidence = std::mem::take(&mut self.units[unit].evidence);
        let own_moved = self.units[unit].own_moved;

        let is_rust = ov.arena.language == LanguageId::Rust;
        // Rust structs, enums and unions: decided member by member.
        if is_rust && od.role == SemanticRole::ClassOrStructDef {
            let constructible = rust::is_constructible(ov.arena, od.node);
            let non_exhaustive = rust::is_non_exhaustive(ov.arena, od.node);
            for e in &mut evidence {
                e.category = self.rust_member_category(e, od, nd, constructible, non_exhaustive);
            }
        }
        // Rust traits: implementations break when the trait gains a
        // supertrait, an associated type or a constant without a default.
        else if is_rust && od.role == SemanticRole::InterfaceOrTraitDef {
            for e in &mut evidence {
                e.category = match e.act {
                    _ if !od.is_exported => ChangeCategory::Structural,
                    Act::Deleted | Act::Updated => ChangeCategory::BreakingApi,
                    Act::Inserted
                        if e.new.is_some_and(|l| {
                            rust::is_required_trait_item(
                                self.new_view(l.file).arena,
                                nd.node,
                                l.node,
                            )
                        }) =>
                    {
                        ChangeCategory::BreakingApi
                    }
                    _ => ChangeCategory::Structural,
                };
            }
        }
        // Go structs and interfaces: decided member by member.
        else if ov.arena.language == LanguageId::Go
            && matches!(
                od.role,
                SemanticRole::ClassOrStructDef | SemanticRole::InterfaceOrTraitDef
            )
        {
            let sealed = od.role == SemanticRole::InterfaceOrTraitDef
                && go::has_unexported_method(nv.arena, nd.node);
            for e in &mut evidence {
                e.category = self.go_member_category(e, od, sealed);
            }
        }
        // Types have no runtime behavior; removing or changing a member of an
        // exported interface or type breaks its users.
        else if matches!(
            od.role,
            SemanticRole::InterfaceOrTraitDef | SemanticRole::TypeAliasDef
        ) {
            for e in &mut evidence {
                e.category = if od.is_exported && matches!(e.act, Act::Deleted | Act::Updated) {
                    ChangeCategory::BreakingApi
                } else {
                    ChangeCategory::Structural
                };
            }
        }

        let lines = Some((Some(od.span.start_line), Some(nd.span.start_line)));
        let api = |kind: EvidenceKind, detail: String| RawEvidence {
            kind,
            category: ChangeCategory::BreakingApi,
            old: None,
            new: None,
            lines,
            detail,
            act: Act::Updated,
            rename: None,
            hidden: false,
        };
        let name_changed = od.name != nd.name;
        if od.is_exported {
            if !nd.is_exported {
                evidence.push(api(
                    EvidenceKind::ExportRemoved,
                    format!("`{}` is no longer exported", od.qualified_name),
                ));
            } else {
                for name in &od.export_names {
                    // A renamed export is reported once, below.
                    if !nd.export_names.contains(name) && !(name_changed && *name == od.name) {
                        evidence.push(api(
                            EvidenceKind::ExportRemoved,
                            format!("export name `{name}` removed"),
                        ));
                    }
                }
            }
            if name_changed {
                evidence.push(api(
                    EvidenceKind::ExportRemoved,
                    format!("exported `{}` renamed to `{}`", od.name, nd.name),
                ));
            }
            if nd.is_exported
                && let (Some(a), Some(b)) = (&od.signature, &nd.signature)
            {
                for message in signature::breaking_changes(a, b, ov.arena.language) {
                    evidence.push(api(EvidenceKind::SignatureChanged, message));
                }
            }
            if is_rust && nd.is_exported {
                Self::rust_api_evidence(ov.arena, nv.arena, od, nd, &api, &mut evidence);
            }
        }

        let cross_file = o.file != n.file;
        let updated = evidence.iter().any(|e| !e.hidden);
        let action = if name_changed {
            EditAction::Renamed
        } else if own_moved && cross_file {
            if updated {
                EditAction::CrossFileMovedAndUpdated
            } else {
                EditAction::CrossFileMoved
            }
        } else if own_moved {
            if updated {
                EditAction::MovedAndUpdated
            } else {
                EditAction::Moved
            }
        } else if updated || own_text(ov, Some(o.def)) != own_text(nv, Some(n.def)) {
            EditAction::Updated
        } else {
            return None;
        };
        let base = match action {
            EditAction::Updated => ChangeCategory::Cosmetic,
            _ => ChangeCategory::Structural,
        };
        let category = evidence
            .iter()
            .filter(|e| !e.hidden)
            .map(|e| e.category)
            .fold(base, Ord::max);

        let (old_span, new_span) = (line_range(&od.span), line_range(&nd.span));
        if action != EditAction::Updated {
            marks.mark(true, o.file, old_span, ChangeCategory::Structural);
            marks.mark(false, n.file, new_span, ChangeCategory::Structural);
        }
        let (evidence, truncated) = self.finish_evidence(evidence, options, marks);
        let summary = summary(action, category, od.role, Some(od), Some(nd), ov, nv);
        Some(SemanticChange {
            id: String::new(),
            file_path: nv.arena.file_path.clone(),
            old_file_path: (ov.arena.file_path != nv.arena.file_path)
                .then(|| ov.arena.file_path.clone()),
            symbol: Some(nd.qualified_name.clone()),
            old_symbol: (od.qualified_name != nd.qualified_name).then(|| od.qualified_name.clone()),
            role: nd.role,
            action,
            category,
            is_exported: od.is_exported || nd.is_exported,
            old_span: Some(old_span),
            new_span: Some(new_span),
            evidence,
            evidence_truncated: truncated,
            summary,
        })
    }

    /// Category of a change to a Rust struct, enum or union (SPEC §6.7).
    /// Attributes (`#[serde(rename = "x")]`) and enum discriminants change
    /// behavior. In an exported type, removing or changing a `pub` field or
    /// a variant breaks its users, and so does a change to the header
    /// (generics, `where` clause); a new variant breaks exhaustive matches
    /// unless the enum is `#[non_exhaustive]`, and a new field breaks struct
    /// literals if every field was `pub` (`constructible`). Making a field
    /// more visible is structural, making it less visible is breaking.
    fn rust_member_category(
        &self,
        e: &RawEvidence,
        old: &SymbolDef,
        new: &SymbolDef,
        constructible: bool,
        non_exhaustive: bool,
    ) -> ChangeCategory {
        use ChangeCategory::*;
        let (loc, view, def_node) = match (e.act, e.old, e.new) {
            (Act::Inserted, _, Some(l)) | (_, None, Some(l)) => {
                (l, self.new_view(l.file), new.node)
            }
            (_, Some(l), _) => (l, self.old_view(l.file), old.node),
            _ => return e.category,
        };
        let arena = view.arena;
        let member = rust::member(arena, def_node, loc.node);
        if rust::in_attribute(arena, loc.node, member.unwrap_or(def_node))
            || member.is_some_and(|m| rust::in_discriminant(arena, loc.node, m))
        {
            return Behavioral;
        }
        if !old.is_exported {
            return Structural;
        }
        let Some(member) = member else {
            return if e.act == Act::Moved {
                Structural
            } else {
                BreakingApi
            };
        };
        let item = rust::item_of(arena, member);
        let visible = rust::member_is_pub(arena, member);
        let is_variant = arena.kind(item) == "enum_variant";
        let positional = arena
            .parent(member)
            .is_some_and(|b| arena.kind(b) == "ordered_field_declaration_list");
        let visibility = arena.kind(item) == "visibility_modifier"
            || rust::in_visibility(arena, loc.node, member);
        match e.act {
            // Tuple fields are positional; variant order sets discriminants.
            Act::Moved if positional && visible => BreakingApi,
            Act::Moved if is_variant => Behavioral,
            Act::Moved => Structural,
            // A new `pub` on a private field widens it; inside an existing
            // visibility (`pub` -> `pub(crate)`) it narrows it.
            Act::Inserted if visibility => {
                let whole = loc.node == item || loc.node == member;
                if whole || visible {
                    Structural
                } else {
                    BreakingApi
                }
            }
            Act::Inserted if loc.node == member || loc.node == item => {
                if is_variant {
                    if non_exhaustive {
                        Structural
                    } else {
                        BreakingApi
                    }
                } else if constructible {
                    BreakingApi
                } else {
                    Structural
                }
            }
            _ if visible => BreakingApi,
            _ => Structural,
        }
    }

    /// API evidence of a Rust definition that the member rules do not see:
    /// a derived trait removed, a type made `#[non_exhaustive]`, a trait
    /// method that lost its default body.
    fn rust_api_evidence(
        oa: &AstArena,
        na: &AstArena,
        od: &SymbolDef,
        nd: &SymbolDef,
        api: &dyn Fn(EvidenceKind, String) -> RawEvidence,
        evidence: &mut Vec<RawEvidence>,
    ) {
        if od.role == SemanticRole::ClassOrStructDef {
            let new_derives = rust::derives(na, nd.node);
            for name in rust::derives(oa, od.node) {
                if !new_derives.contains(&name) {
                    evidence.push(api(
                        EvidenceKind::ExportRemoved,
                        format!("derived trait `{name}` removed"),
                    ));
                }
            }
            if !rust::is_non_exhaustive(oa, od.node) && rust::is_non_exhaustive(na, nd.node) {
                evidence.push(api(
                    EvidenceKind::SignatureChanged,
                    "became `#[non_exhaustive]`".to_string(),
                ));
            }
        }
        if od.role == SemanticRole::MethodDef
            && !rust::is_required_method(oa, od.node)
            && rust::is_required_method(na, nd.node)
        {
            evidence.push(api(
                EvidenceKind::SignatureChanged,
                "default body removed: every implementation must define it".to_string(),
            ));
        }
    }

    /// Category of a change to a member of a Go struct or interface `def`
    /// (SPEC §6.7). Removing or changing an exported member of an exported
    /// type breaks its users; so does adding a method to an exported
    /// interface that outside code can implement (not `sealed`). Field tags
    /// change behavior; anything else is structural.
    fn go_member_category(&self, e: &RawEvidence, def: &SymbolDef, sealed: bool) -> ChangeCategory {
        use ChangeCategory::*;
        let (loc, view) = match (e.act, e.old, e.new) {
            (Act::Inserted, _, Some(l)) | (_, None, Some(l)) => (l, self.new_view(l.file)),
            (_, Some(l), _) => (l, self.old_view(l.file)),
            _ => return e.category,
        };
        let member = go::member(view.arena, loc.node);
        if member.is_some_and(|m| go::in_tag(view.arena, loc.node, m)) {
            return Behavioral;
        }
        if !def.is_exported {
            return Structural;
        }
        let visible = member.is_none_or(|m| go::member_is_exported(view.arena, m));
        let is_interface = def.role == SemanticRole::InterfaceOrTraitDef;
        match e.act {
            Act::Deleted | Act::Updated if visible => BreakingApi,
            Act::Inserted if is_interface && visible && !sealed => BreakingApi,
            _ => Structural,
        }
    }

    fn deleted_change(
        &mut self,
        unit: usize,
        o: DefRef,
        options: &DiffOptions,
        marks: &mut LineMarks,
    ) -> Option<SemanticChange> {
        let ov = self.old_view(o.file);
        // Only the outermost deleted definition is reported.
        if let Some(parent) = ov.enclosing_def(o.def)
            && self.units[self.old_unit[o.file as usize][parent]]
                .new
                .is_none()
        {
            return None;
        }
        let od = ov.def(o.def);
        let mut evidence = std::mem::take(&mut self.units[unit].evidence);
        let category = if od.is_exported {
            evidence.push(RawEvidence {
                kind: EvidenceKind::ExportRemoved,
                category: ChangeCategory::BreakingApi,
                old: None,
                new: None,
                lines: Some((Some(od.span.start_line), None)),
                detail: format!("exported `{}` deleted", od.qualified_name),
                act: Act::Deleted,
                rename: None,
                hidden: false,
            });
            ChangeCategory::BreakingApi
        } else {
            let dangling = self.dangling_references(o.file, od);
            if dangling.is_empty() {
                ChangeCategory::Structural
            } else {
                for line in dangling {
                    evidence.push(RawEvidence {
                        kind: EvidenceKind::DanglingReference,
                        category: ChangeCategory::Behavioral,
                        old: None,
                        new: None,
                        lines: Some((None, Some(line))),
                        detail: format!("`{}` is still referenced", od.name),
                        act: Act::Deleted,
                        rename: None,
                        hidden: false,
                    });
                }
                ChangeCategory::Behavioral
            }
        };
        let old_span = line_range(&od.span);
        marks.mark(true, o.file, old_span, category);
        let (evidence, truncated) = self.finish_evidence(evidence, options, marks);
        Some(SemanticChange {
            id: String::new(),
            file_path: ov.arena.file_path.clone(),
            old_file_path: None,
            symbol: None,
            old_symbol: Some(od.qualified_name.clone()),
            role: od.role,
            action: EditAction::Deleted,
            category,
            is_exported: od.is_exported,
            old_span: Some(old_span),
            new_span: None,
            evidence,
            evidence_truncated: truncated,
            summary: summary(
                EditAction::Deleted,
                category,
                od.role,
                Some(od),
                None,
                ov,
                ov,
            ),
        })
    }

    /// Lines in the head version of the same file pair that still refer to
    /// a deleted private definition (SPEC §6.7). Cross-file references are
    /// the call graph's job (SPEC §7.4).
    fn dangling_references(&self, file: u32, deleted: &SymbolDef) -> Vec<u32> {
        let Some(view) = &self.sides.new[file as usize] else {
            return Vec::new();
        };
        let parsed = view.parsed;
        let name = deleted.name.as_str();
        let still_defined = parsed.definitions.iter().any(|d| d.name == name)
            || parsed
                .references
                .iter()
                .any(|r| matches!(&r.kind, ReferenceKind::Import { local, .. } if local == name));
        if still_defined {
            return Vec::new();
        }
        let mut lines: Vec<u32> = parsed
            .references
            .iter()
            .filter(|r| r.target == name)
            .filter(|r| {
                !matches!(
                    r.kind,
                    ReferenceKind::Import { .. } | ReferenceKind::ReExport { .. }
                )
            })
            .map(|r| r.span.start_line)
            .collect();
        lines.sort_unstable();
        lines.dedup();
        lines
    }

    fn inserted_change(
        &self,
        n: DefRef,
        options: &DiffOptions,
        marks: &mut LineMarks,
    ) -> Option<SemanticChange> {
        let nv = self.new_view(n.file);
        if let Some(parent) = nv.enclosing_def(n.def)
            && self.units[self.new_unit[n.file as usize][parent]]
                .old
                .is_none()
        {
            return None;
        }
        let nd = nv.def(n.def);
        let mut evidence = Vec::new();
        // A Rust trait method without a default body, added to an existing
        // exported trait: every implementation must now define it.
        let category = if nv.arena.language == LanguageId::Rust
            && nd.is_exported
            && rust::is_required_method(nv.arena, nd.node)
        {
            evidence.push(RawEvidence {
                kind: EvidenceKind::SignatureChanged,
                category: ChangeCategory::BreakingApi,
                old: None,
                new: None,
                lines: Some((None, Some(nd.span.start_line))),
                detail: format!(
                    "required method `{}` added to an exported trait",
                    nd.qualified_name
                ),
                act: Act::Inserted,
                rename: None,
                hidden: false,
            });
            ChangeCategory::BreakingApi
        } else {
            ChangeCategory::Behavioral
        };
        let new_span = line_range(&nd.span);
        marks.mark(false, n.file, new_span, category);
        let (evidence, truncated) = self.finish_evidence(evidence, options, marks);
        Some(SemanticChange {
            id: String::new(),
            file_path: nv.arena.file_path.clone(),
            old_file_path: None,
            symbol: Some(nd.qualified_name.clone()),
            old_symbol: None,
            role: nd.role,
            action: EditAction::Inserted,
            category,
            is_exported: nd.is_exported,
            old_span: None,
            new_span: Some(new_span),
            evidence,
            evidence_truncated: truncated,
            summary: summary(
                EditAction::Inserted,
                category,
                nd.role,
                None,
                Some(nd),
                nv,
                nv,
            ),
        })
    }

    fn module_change(
        &mut self,
        unit: usize,
        file: u32,
        options: &DiffOptions,
        marks: &mut LineMarks,
    ) -> Option<SemanticChange> {
        let ov = self.sides.old[file as usize].as_ref();
        let nv = self.sides.new[file as usize].as_ref();
        let mut evidence = std::mem::take(&mut self.units[unit].evidence);
        if let (Some(o), Some(n)) = (ov, nv)
            && n.arena.language == LanguageId::Rust
        {
            evidence.extend(removed_reexports(o, n));
        }
        let has_evidence = evidence.iter().any(|e| !e.hidden);
        let action = match (ov, nv) {
            (None, Some(_)) if has_evidence => EditAction::Inserted,
            (Some(_), None) if has_evidence => EditAction::Deleted,
            (Some(o), Some(n)) if has_evidence || own_text(o, None) != own_text(n, None) => {
                EditAction::Updated
            }
            _ => return None,
        };
        let category = evidence
            .iter()
            .filter(|e| !e.hidden)
            .map(|e| e.category)
            .fold(ChangeCategory::Cosmetic, Ord::max);
        let hull = |old_side: bool| -> Option<LineRange> {
            let lines: Vec<u32> = evidence
                .iter()
                .filter(|e| !e.hidden)
                .filter_map(|e| {
                    let loc = if old_side { e.old } else { e.new }?;
                    let view = if old_side {
                        self.old_view(loc.file)
                    } else {
                        self.new_view(loc.file)
                    };
                    (loc.file == file).then(|| view.arena.node(loc.node).span.start_line)
                })
                .collect();
            Some(LineRange {
                start: *lines.iter().min()?,
                end: *lines.iter().max()?,
            })
        };
        let (old_span, new_span) = (hull(true), hull(false));
        let (evidence, truncated) = self.finish_evidence(evidence, options, marks);
        let path_view = nv.or(ov).expect("a file pair has at least one side");
        let old_path = ov
            .map(|v| v.arena.file_path.clone())
            .filter(|p| *p != path_view.arena.file_path);
        Some(SemanticChange {
            id: String::new(),
            file_path: path_view.arena.file_path.clone(),
            old_file_path: old_path,
            symbol: Some(MODULE_SYMBOL.to_string()),
            old_symbol: None,
            role: SemanticRole::Module,
            action,
            category,
            is_exported: false,
            old_span,
            new_span,
            evidence,
            evidence_truncated: truncated,
            summary: summary(
                action,
                category,
                SemanticRole::Module,
                None,
                None,
                path_view,
                path_view,
            ),
        })
    }

    /// Converts, merges per line, marks changed lines and keeps at most
    /// `max_evidence` entries (highest categories first), in line order.
    fn finish_evidence(
        &self,
        raw: Vec<RawEvidence>,
        options: &DiffOptions,
        marks: &mut LineMarks,
    ) -> (Vec<Evidence>, u32) {
        let mut out: Vec<Evidence> = Vec::new();
        let mut seen = BTreeSet::new();
        for e in raw {
            if let Some(o) = e.old {
                let range = line_range(&self.old_view(o.file).arena.node(o.node).span);
                marks.mark(true, o.file, range, e.category);
            }
            if let Some(n) = e.new {
                let range = line_range(&self.new_view(n.file).arena.node(n.node).span);
                marks.mark(false, n.file, range, e.category);
            }
            if e.hidden {
                continue;
            }
            let (old_line, new_line) = e.lines.unwrap_or((
                e.old
                    .map(|o| self.old_view(o.file).arena.node(o.node).span.start_line),
                e.new
                    .map(|n| self.new_view(n.file).arena.node(n.node).span.start_line),
            ));
            if !seen.insert((e.kind, old_line, new_line, e.detail.clone())) {
                continue;
            }
            out.push(Evidence {
                kind: e.kind,
                category: e.category,
                old_line,
                new_line,
                detail: e.detail,
            });
        }
        let line_key = |e: &Evidence| {
            (
                e.new_line.or(e.old_line).unwrap_or(0),
                e.old_line.unwrap_or(0),
                e.kind,
                e.detail.clone(),
            )
        };
        out.sort_by(|a, b| {
            b.category
                .cmp(&a.category)
                .then_with(|| line_key(a).cmp(&line_key(b)))
        });
        let truncated = out.len().saturating_sub(options.max_evidence);
        out.truncate(options.max_evidence);
        out.sort_by_key(line_key);
        (out, u32::try_from(truncated).unwrap_or(u32::MAX))
    }
}

/// Names that a Rust file re-exported with `pub use` and no longer does
/// (`pub use pricing::{discount, price_of}` -> `pub use pricing::price_of`).
fn removed_reexports(old: &FileView<'_>, new: &FileView<'_>) -> Vec<RawEvidence> {
    let exported = |view: &FileView<'_>| -> BTreeMap<String, u32> {
        let mut out = BTreeMap::new();
        for r in &view.parsed.references {
            if let ReferenceKind::ReExport { exported, .. } = &r.kind {
                out.entry(exported.clone()).or_insert(r.span.start_line);
            }
        }
        out
    };
    let still = exported(new);
    exported(old)
        .into_iter()
        .filter(|(name, _)| !still.contains_key(name))
        .map(|(name, line)| RawEvidence {
            kind: EvidenceKind::ExportRemoved,
            category: ChangeCategory::BreakingApi,
            old: None,
            new: None,
            lines: Some((Some(line), None)),
            detail: format!("re-export `{name}` removed"),
            act: Act::Deleted,
            rename: None,
            hidden: false,
        })
        .collect()
}

fn dedup_units(a: usize, b: usize) -> Vec<usize> {
    if a == b { vec![a] } else { vec![a, b] }
}

/// A node that only wraps definitions, such as `export function f() {}` or
/// `const f = () => {}`: the definitions are reported on their own.
fn is_definition_wrapper(view: &FileView<'_>, id: NodeId) -> bool {
    !wrapped_definitions(view, id).is_empty()
}

/// The outermost definitions inside `id` if `id` is a definition wrapper:
/// apart from them it holds at most a few tokens (`export`, `const`...).
pub(crate) fn wrapped_definitions(view: &FileView<'_>, id: NodeId) -> Vec<usize> {
    if view.def_at.contains_key(&id) {
        return Vec::new();
    }
    let end = id + view.size(id);
    let mut inner = 0;
    let mut found = Vec::new();
    let mut x = id + 1;
    while x < end {
        if let Some(&k) = view.def_at.get(&x) {
            found.push(k);
            inner += view.size(x);
            x += view.size(x);
        } else {
            x += 1;
        }
    }
    if view.size(id) - inner <= 4 {
        found
    } else {
        Vec::new()
    }
}

/// The outermost wrapper of a definition node (the node itself if none),
/// never going above `stop`.
fn outer_wrapper(view: &FileView<'_>, def_node: NodeId, stop: NodeId) -> NodeId {
    let mut current = def_node;
    while let Some(p) = view.parent(current) {
        if p == stop || !is_definition_wrapper(view, p) {
            break;
        }
        current = p;
    }
    current
}

/// Maps a node action to an evidence kind and category (SPEC §6.6 rule 5).
fn classify(
    view: &FileView<'_>,
    id: NodeId,
    act: Act,
    unit_root: NodeId,
) -> (EvidenceKind, ChangeCategory) {
    use ChangeCategory::*;
    use EvidenceKind::*;

    let arena = view.arena;
    let mut import = None;
    let mut export = None;
    let mut in_declaration = false;
    let mut type_annotation = false;
    let mut condition = false;
    let mut parameters = false;
    let mut default_value = false;
    let mut flow: Option<SemanticRole> = None;
    let mut statement_passed = false;
    let mut package_clause = false;

    let mut cursor = Some(id);
    while let Some(c) = cursor {
        if c == unit_root {
            break;
        }
        let node = arena.node(c);
        package_clause |= arena.kind(c) == "package_clause";
        match node.role {
            SemanticRole::ImportDecl => {
                import.get_or_insert(c);
            }
            SemanticRole::ExportDecl if !in_declaration => {
                export.get_or_insert(c);
            }
            SemanticRole::TypeAnnotation => type_annotation = true,
            SemanticRole::ReturnOrThrow | SemanticRole::CallExpr
                if flow.is_none() && !statement_passed =>
            {
                flow = Some(node.role);
            }
            _ => {}
        }
        if let Some(field) = node.field {
            match field {
                "condition" => {
                    condition |= node
                        .parent
                        .is_some_and(|p| arena.node(p).role == SemanticRole::ControlFlow);
                }
                "declaration" => in_declaration = true,
                grammar::PARAMETERS_FIELD if !parameters => {
                    // Only the unit's own parameter list, not a callback's.
                    let function = node.parent;
                    parameters = function == Some(unit_root)
                        || function.and_then(|f| arena.parent(f)) == Some(unit_root);
                }
                _ => {}
            }
            if grammar::DEFAULT_VALUE_FIELDS.contains(&field) && !parameters {
                default_value = true;
                in_declaration = true;
            }
        }
        if node
            .parent
            .is_some_and(|p| BLOCK_KINDS.contains(&arena.kind(p)))
        {
            statement_passed = true;
        }
        cursor = node.parent;
    }

    let node = arena.node(id);
    let is_statement = node
        .parent
        .is_some_and(|p| BLOCK_KINDS.contains(&arena.kind(p)));
    if let Some(import) = import {
        let side_effect = grammar::is_side_effect_import(arena, import);
        let category = match act {
            Act::Moved if side_effect => Structural,
            Act::Moved => Cosmetic,
            Act::Inserted | Act::Deleted if side_effect && import == id => Behavioral,
            _ => Structural,
        };
        return (ImportChanged, category);
    }
    if let Some(export) = export {
        if act == Act::Deleted && export == id && grammar::is_reexport(arena, export) {
            return (ExportRemoved, BreakingApi);
        }
        return (ExportChanged, Structural);
    }
    // Go `package pricing`: the name importers refer to the package by, not
    // code that runs. It comes and goes with every added or deleted file.
    if package_clause {
        return (ExportChanged, Structural);
    }
    if type_annotation {
        return (TypeAnnotationChanged, Structural);
    }
    if parameters && !default_value {
        return (SignatureChanged, Structural);
    }
    if act == Act::Updated && !node.is_named {
        return (OperatorChanged, Behavioral);
    }
    if condition {
        return (ConditionChanged, Behavioral);
    }
    if node.role == SemanticRole::Literal && act != Act::Moved {
        return (LiteralChanged, Behavioral);
    }
    if is_statement {
        match act {
            Act::Inserted if node.role != SemanticRole::ReturnOrThrow => {
                return (StatementInserted, Behavioral);
            }
            Act::Deleted if node.role != SemanticRole::ReturnOrThrow => {
                return (StatementDeleted, Behavioral);
            }
            Act::Moved => return (StatementMoved, Behavioral),
            _ => {}
        }
    }
    match flow {
        Some(SemanticRole::ReturnOrThrow) => (ReturnOrThrowChanged, Behavioral),
        Some(SemanticRole::CallExpr) => (CallChanged, Behavioral),
        _ => match act {
            Act::Inserted => (StatementInserted, Behavioral),
            Act::Deleted => (StatementDeleted, Behavioral),
            Act::Updated => (ExpressionChanged, Behavioral),
            Act::Moved => (StatementMoved, Behavioral),
        },
    }
}

/// Source text of a unit without its nested definitions: equal hashes with
/// different own text means a cosmetic change (comments, formatting).
/// `def` is `None` for the module.
///
/// Nested definitions are cut out together with their wrappers. For the
/// module the remaining pieces are trimmed and whitespace-collapsed, so that
/// adding, removing or moving a definition does not look like reformatted
/// module code.
fn own_text(view: &FileView<'_>, def: Option<usize>) -> String {
    let source = &*view.arena.source;
    let (range, stop) = match def {
        Some(k) => (view.def(k).span.byte_range(), view.def(k).node),
        None => (0..source.len(), view.arena.root),
    };
    let mut nested: Vec<std::ops::Range<usize>> = (0..view.defs().len())
        .filter(|&j| view.enclosing_def(j) == def && Some(j) != def)
        .map(|j| {
            let outer = outer_wrapper(view, view.def(j).node, stop);
            view.arena.node(outer).span.byte_range()
        })
        .filter(|r| r.start >= range.start && r.end <= range.end)
        .collect();
    nested.sort_by_key(|r| (r.start, r.end));
    let mut pieces = Vec::new();
    let mut cursor = range.start;
    for r in nested {
        if r.start >= cursor {
            pieces.push(&source[cursor..r.start]);
            cursor = r.end;
        }
    }
    pieces.push(&source[cursor..range.end]);
    if def.is_some() {
        return pieces.join("\u{0}");
    }
    pieces
        .iter()
        .map(|p| p.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// First line of a node's text with whitespace collapsed, at most 60 chars.
fn snippet(view: &FileView<'_>, id: NodeId) -> String {
    let text = view.arena.text(id);
    let collapsed: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = collapsed.chars();
    let short: String = chars.by_ref().take(60).collect();
    if chars.next().is_some() {
        format!("{short}...")
    } else {
        short
    }
}

fn noun(role: SemanticRole, language: LanguageId) -> &'static str {
    match role {
        SemanticRole::FunctionDef => "function",
        SemanticRole::MethodDef => "method",
        SemanticRole::ClassOrStructDef if language == LanguageId::Go => "struct",
        SemanticRole::ClassOrStructDef => "class",
        SemanticRole::InterfaceOrTraitDef => "interface",
        SemanticRole::TypeAliasDef => "type",
        SemanticRole::Module => "module code",
        _ => "symbol",
    }
}

/// Rust names its kinds of types: `struct`, `enum`, `union`, `trait`.
fn rust_noun(view: &FileView<'_>, def: &SymbolDef) -> Option<&'static str> {
    if view.arena.language != LanguageId::Rust {
        return None;
    }
    match view.arena.kind(rust::item_of(view.arena, def.node)) {
        "struct_item" => Some("struct"),
        "enum_item" => Some("enum"),
        "union_item" => Some("union"),
        "trait_item" => Some("trait"),
        "macro_definition" => Some("macro"),
        _ => None,
    }
}

fn summary(
    action: EditAction,
    category: ChangeCategory,
    role: SemanticRole,
    old: Option<&SymbolDef>,
    new: Option<&SymbolDef>,
    old_view: &FileView<'_>,
    new_view: &FileView<'_>,
) -> String {
    let noun = new
        .map(|d| (new_view, d))
        .or(old.map(|d| (old_view, d)))
        .and_then(|(view, d)| rust_noun(view, d))
        .unwrap_or_else(|| noun(role, new_view.arena.language));
    let name = new
        .or(old)
        .map_or(MODULE_SYMBOL, |d| d.qualified_name.as_str());
    let lines = || {
        format!(
            "L{} -> L{}",
            old.map_or(0, |d| d.span.start_line),
            new.map_or(0, |d| d.span.start_line)
        )
    };
    let paths = || {
        format!(
            "{} -> {}",
            old_view.arena.file_path, new_view.arena.file_path
        )
    };
    if role == SemanticRole::Module {
        return match action {
            EditAction::Inserted => "Added module-level code".to_string(),
            EditAction::Deleted => "Removed module-level code".to_string(),
            _ if category == ChangeCategory::Cosmetic => {
                "Reformatted module-level code (no semantic change)".to_string()
            }
            _ => "Changed module-level code".to_string(),
        };
    }
    match action {
        EditAction::Inserted => format!("Added {noun} `{name}`"),
        EditAction::Deleted => format!("Removed {noun} `{name}`"),
        EditAction::Renamed => format!(
            "Renamed {noun} `{}` to `{}`",
            old.map_or("", |d| d.qualified_name.as_str()),
            name
        ),
        EditAction::Moved => format!("Moved {noun} `{name}`: {}", lines()),
        EditAction::MovedAndUpdated => format!("Moved and changed {noun} `{name}`: {}", lines()),
        EditAction::CrossFileMoved => format!("Moved {noun} `{name}`: {}", paths()),
        EditAction::CrossFileMovedAndUpdated => {
            format!("Moved and changed {noun} `{name}`: {}", paths())
        }
        EditAction::Updated if category == ChangeCategory::Cosmetic => {
            format!("Reformatted {noun} `{name}` (no semantic change)")
        }
        EditAction::Updated => format!("Changed {noun} `{name}`"),
    }
}
