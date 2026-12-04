//! Merkle hashing of IR nodes (SPEC §6.3).
//!
//! Fields are length-prefixed and the leaf/internal cases carry different tag
//! bytes, so distinct trees can never produce the same byte stream.

use crate::types::Hash32;

const LEAF_TAG: u8 = 0x00;
const INTERNAL_TAG: u8 = 0x01;

pub(crate) fn leaf_hash(kind: &str, label: &str) -> Hash32 {
    let mut hasher = blake3::Hasher::new();
    hasher.update(&[LEAF_TAG]);
    update_prefixed(&mut hasher, kind.as_bytes());
    update_prefixed(&mut hasher, label.as_bytes());
    *hasher.finalize().as_bytes()
}

pub(crate) fn internal_hash(kind: &str, children: &[Hash32]) -> Hash32 {
    let mut hasher = blake3::Hasher::new();
    hasher.update(&[INTERNAL_TAG]);
    update_prefixed(&mut hasher, kind.as_bytes());
    hasher.update(&len_u32(children.len()).to_le_bytes());
    for child in children {
        hasher.update(child);
    }
    *hasher.finalize().as_bytes()
}

fn update_prefixed(hasher: &mut blake3::Hasher, bytes: &[u8]) {
    hasher.update(&len_u32(bytes.len()).to_le_bytes());
    hasher.update(bytes);
}

fn len_u32(len: usize) -> u32 {
    u32::try_from(len).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kind_and_label_boundaries_are_unambiguous() {
        assert_ne!(leaf_hash("ab", "c"), leaf_hash("a", "bc"));
        assert_ne!(leaf_hash("a", ""), internal_hash("a", &[]));
    }

    #[test]
    fn child_order_matters() {
        let a = leaf_hash("identifier", "a");
        let b = leaf_hash("identifier", "b");
        assert_ne!(
            internal_hash("args", &[a, b]),
            internal_hash("args", &[b, a])
        );
    }
}
