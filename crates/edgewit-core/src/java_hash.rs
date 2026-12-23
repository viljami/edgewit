//! Java's `String.hashCode`, and the order in which a `HashMap` hands out its keys: OpenSearch's answers show it where it
//! keeps fields in one.

/// `text.hashCode()`.
#[must_use]
pub fn hash(text: &str) -> i32 {
    text.encode_utf16().fold(0_i32, |hash, unit| {
        hash.wrapping_mul(31).wrapping_add(i32::from(unit))
    })
}

/// Puts `items`, which stand in the order they are inserted, in the order a Java `HashMap` with their `key`s iterates: by
/// bucket of the hash, spread as `HashMap.hash` does, in a table grown from 16 by doubling while more than three quarters
/// full.
pub fn in_map_order<T>(items: &mut [T], key: impl Fn(&T) -> &str) {
    let mut capacity: u32 = 16;
    while items.len() * 4 > usize::try_from(capacity).unwrap_or(usize::MAX) * 3 {
        capacity *= 2;
    }
    items.sort_by_key(|item| {
        let hash = hash(key(item)).cast_unsigned();
        (hash ^ (hash >> 16)) & (capacity - 1)
    });
}

#[cfg(test)]
mod tests;
