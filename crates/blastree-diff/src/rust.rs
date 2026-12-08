//! Rust members of structs, enums, unions and traits (SPEC §6.7): which
//! member a change touches, whether code outside the crate can use it, and
//! the attributes that are part of a type's API.

use std::collections::BTreeSet;

use blastree_ast::{AstArena, NodeId, lang::ATTRIBUTED_ITEM};

/// The item node of a definition node: the node itself, or the annotated
/// node of an attributed item.
pub(crate) fn item_of(arena: &AstArena, id: NodeId) -> NodeId {
    if arena.kind(id) == ATTRIBUTED_ITEM {
        arena.children(id).last().copied().unwrap_or(id)
    } else {
        id
    }
}

/// `pub` without a restriction (`pub(crate)` keeps an item in its crate).
/// A visibility is one leaf whose label is its canonical text.
fn is_pub_modifier(arena: &AstArena, id: NodeId) -> bool {
    arena.kind(id) == "visibility_modifier" && arena.label(id) == Some("pub")
}

fn is_pub(arena: &AstArena, item: NodeId) -> bool {
    arena
        .children(item)
        .iter()
        .any(|&c| is_pub_modifier(arena, c))
}

/// The attributes of a definition node as (path, arguments) pairs, such as
/// `("derive", "(Debug, Clone)")` with whitespace removed.
fn attributes(arena: &AstArena, def_node: NodeId) -> Vec<(String, String)> {
    if arena.kind(def_node) != ATTRIBUTED_ITEM {
        return Vec::new();
    }
    let compact = |id: NodeId| arena.canonical_text(id).replace(' ', "");
    arena
        .children(def_node)
        .iter()
        .filter(|&&c| arena.kind(c) == "attribute_item")
        .filter_map(|&c| arena.named_children(c).next())
        .map(|attribute| {
            let mut path = String::new();
            let mut arguments = String::new();
            for child in arena.named_children(attribute) {
                match arena.node(child).field {
                    Some("arguments" | "value") => arguments = compact(child),
                    _ if path.is_empty() => path = compact(child),
                    _ => {}
                }
            }
            (path, arguments)
        })
        .collect()
}

/// The traits a definition derives (`#[derive(Debug, serde::Serialize)]`).
pub(crate) fn derives(arena: &AstArena, def_node: NodeId) -> BTreeSet<String> {
    attributes(arena, def_node)
        .into_iter()
        .filter(|(path, _)| path == "derive")
        .flat_map(|(_, arguments)| {
            arguments
                .trim_start_matches('(')
                .trim_end_matches(')')
                .split(',')
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .collect()
}

/// `#[non_exhaustive]`: outside crates cannot build the type with a literal
/// or match it exhaustively, so it may gain fields and variants.
pub(crate) fn is_non_exhaustive(arena: &AstArena, def_node: NodeId) -> bool {
    attributes(arena, def_node)
        .iter()
        .any(|(path, _)| path == "non_exhaustive")
}

/// The field or variant of the struct, enum or union `def_node` that
/// contains `id` (a direct child of the body, possibly an attributed item),
/// or `None` for the header: the name, generics, `where` clause and
/// attributes.
pub(crate) fn member(arena: &AstArena, def_node: NodeId, id: NodeId) -> Option<NodeId> {
    let body = arena.child_by_field(item_of(arena, def_node), "body")?;
    let mut current = id;
    loop {
        let parent = arena.parent(current)?;
        if parent == body {
            return Some(current);
        }
        if parent == def_node {
            return None;
        }
        current = parent;
    }
}

/// True if `id` is inside an attribute between `id` and `stop` (an
/// ancestor of `id`).
pub(crate) fn in_attribute(arena: &AstArena, id: NodeId, stop: NodeId) -> bool {
    let mut current = Some(id);
    while let Some(c) = current {
        if arena.kind(c) == "attribute_item" {
            return true;
        }
        if c == stop {
            return false;
        }
        current = arena.parent(c);
    }
    false
}

/// True if `id` is inside the explicit discriminant of an enum variant
/// (`A = 1`), which changes `as` casts but not the type.
pub(crate) fn in_discriminant(arena: &AstArena, id: NodeId, member: NodeId) -> bool {
    let variant = item_of(arena, member);
    arena.kind(variant) == "enum_variant"
        && arena
            .child_by_field(variant, "value")
            .is_some_and(|v| arena.contains(v, id))
}

/// True if `id` is inside the visibility of a field (`pub`, `pub(crate)`).
pub(crate) fn in_visibility(arena: &AstArena, id: NodeId, member: NodeId) -> bool {
    let mut current = Some(id);
    while let Some(c) = current {
        if arena.kind(c) == "visibility_modifier" {
            return true;
        }
        if c == member {
            return false;
        }
        current = arena.parent(c);
    }
    false
}

/// A member that code outside the crate can use: a `pub` field, a field of a
/// tuple struct after `pub`, or an enum variant (always public).
pub(crate) fn member_is_pub(arena: &AstArena, member: NodeId) -> bool {
    let Some(body) = arena.parent(member) else {
        return false;
    };
    match arena.kind(body) {
        "enum_variant_list" => true,
        // `(pub u32, String)`: a visibility is a sibling before the type.
        "ordered_field_declaration_list" => {
            if is_pub_modifier(arena, item_of(arena, member)) {
                return true;
            }
            let siblings = arena.children(body);
            let index = siblings.iter().position(|&c| c == member).unwrap_or(0);
            index > 0 && is_pub_modifier(arena, item_of(arena, siblings[index - 1]))
        }
        _ => is_pub(arena, item_of(arena, member)),
    }
}

/// True if code outside the crate can build the struct with a literal
/// (`Point { x: 1, y: 2 }` or `Point(1, 2)`), so that a new field breaks it:
/// every field is `pub` and the struct is not `#[non_exhaustive]`.
pub(crate) fn is_constructible(arena: &AstArena, def_node: NodeId) -> bool {
    let item = item_of(arena, def_node);
    if arena.kind(item) != "struct_item" || is_non_exhaustive(arena, def_node) {
        return false;
    }
    let Some(body) = arena.child_by_field(item, "body") else {
        return true;
    };
    match arena.kind(body) {
        "ordered_field_declaration_list" => arena
            .children(body)
            .iter()
            .filter(|&&c| arena.kind(item_of(arena, c)) != "visibility_modifier")
            .all(|&c| member_is_pub(arena, c)),
        _ => arena
            .children(body)
            .iter()
            .all(|&c| member_is_pub(arena, c)),
    }
}

/// A trait item that every implementation must now provide: a supertrait
/// bound, an associated type, or an associated constant without a default.
pub(crate) fn is_required_trait_item(arena: &AstArena, trait_node: NodeId, id: NodeId) -> bool {
    let item = item_of(arena, trait_node);
    if arena
        .child_by_field(item, "bounds")
        .is_some_and(|b| arena.contains(b, id))
    {
        return true;
    }
    let Some(body) = arena.child_by_field(item, "body") else {
        return false;
    };
    let mut current = id;
    while let Some(parent) = arena.parent(current) {
        if parent == body {
            let member = item_of(arena, current);
            return match arena.kind(member) {
                // Stable Rust has no defaults for associated types.
                "associated_type" => true,
                "const_item" => arena.child_by_field(member, "value").is_none(),
                _ => false,
            };
        }
        current = parent;
    }
    false
}

/// A trait method without a default body, which implementations must define.
pub(crate) fn is_required_method(arena: &AstArena, def_node: NodeId) -> bool {
    arena.kind(item_of(arena, def_node)) == "function_signature_item"
}
