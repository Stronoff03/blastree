//! Go members of struct and interface types (SPEC §6.7): which member a
//! change touches, and whether that member is visible outside the package.

use blastree_ast::{AstArena, NodeId};

/// Go exports a name by starting it with an upper-case letter.
fn is_exported(name: &str) -> bool {
    name.chars().next().is_some_and(char::is_uppercase)
}

/// The struct field or interface element that contains `id`, if any.
pub(crate) fn member(arena: &AstArena, id: NodeId) -> Option<NodeId> {
    let mut current = id;
    loop {
        let parent = arena.parent(current)?;
        if matches!(
            arena.kind(parent),
            "field_declaration_list" | "interface_type"
        ) {
            return Some(current);
        }
        current = parent;
    }
}

/// True if `id` is inside the tag of the struct field `member`
/// (`json:"name"`): tags change encoding at run time, not the type.
pub(crate) fn in_tag(arena: &AstArena, id: NodeId, member: NodeId) -> bool {
    arena
        .child_by_field(member, "tag")
        .is_some_and(|tag| arena.contains(tag, id))
}

/// A member that code outside the package can use: an exported field or
/// method, an embedded exported type, or a type element of an interface
/// (an embedded interface or a constraint, which changes the method or
/// type set).
pub(crate) fn member_is_exported(arena: &AstArena, member: NodeId) -> bool {
    match arena.kind(member) {
        "field_declaration" => {
            let mut names = arena.children_by_field(member, "name").peekable();
            if names.peek().is_some() {
                return names.any(|n| arena.label(n).is_some_and(is_exported));
            }
            // An embedded field is named after its type.
            embedded_type_name(arena, member).is_some_and(is_exported)
        }
        "method_elem" => arena
            .child_by_field(member, "name")
            .and_then(|n| arena.label(n))
            .is_some_and(is_exported),
        _ => true,
    }
}

fn embedded_type_name(arena: &AstArena, field: NodeId) -> Option<&str> {
    let mut ty = arena.child_by_field(field, "type")?;
    loop {
        match arena.kind(ty) {
            "pointer_type" => ty = arena.named_children(ty).next()?,
            "generic_type" => ty = arena.child_by_field(ty, "type")?,
            "qualified_type" => ty = arena.child_by_field(ty, "name")?,
            "type_identifier" => return arena.label(ty),
            _ => return None,
        }
    }
}

/// An interface with an unexported method cannot be implemented outside its
/// package, so adding a method to it breaks nobody.
pub(crate) fn has_unexported_method(arena: &AstArena, type_spec: NodeId) -> bool {
    let Some(interface) = arena.child_by_field(type_spec, "type") else {
        return false;
    };
    arena
        .children(interface)
        .iter()
        .any(|&m| arena.kind(m) == "method_elem" && !member_is_exported(arena, m))
}
