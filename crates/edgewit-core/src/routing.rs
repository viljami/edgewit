//! Which shard of an index a document lives in, computed as OpenSearch computes it (ADR 0019), so a document lands
//! in the same shard number on Edgewit as on OpenSearch and per-shard results agree.
//!
//! OpenSearch hashes the routing value (the `_id`) with Murmur3 (x86, 32 bit, seed 0) over its UTF-16 code units,
//! little-endian, then maps the hash to a shard through the index's routing shards:
//! `floor_mod(hash, routing_num_shards) / (routing_num_shards / number_of_shards)`.
//! <https://github.com/opensearch-project/OpenSearch/blob/main/server/src/main/java/org/opensearch/cluster/routing/OperationRouting.java>

/// OpenSearch's upper bound for `index.number_of_shards` and for the routing shards it derives.
pub const MAX_SHARDS: u32 = 1024;

/// The shard of an index with `shards` shards that holds the document routed by `routing` (its `_id`).
#[must_use]
pub fn shard_of(routing: &str, shards: u32) -> u32 {
    let shards = shards.max(1);
    let routing_shards = routing_num_shards(shards);
    let factor = routing_shards / shards;
    // `rem_euclid` is Java's `Math.floorMod` for a positive divisor; the result fits in a u32.
    let slot = i64::from(hash(routing)).rem_euclid(i64::from(routing_shards));
    u32::try_from(slot).unwrap_or(0) / factor
}

/// The shard of `meta` that document `id` with custom `routing` lives in: the routing's when there is one, else the
/// id's (ADR 0097). An empty routing is none, as in OpenSearch.
///
/// # Errors
///
/// `routing_missing_exception` when the index's `_routing` is required and no routing is given.
pub fn document_shard(
    meta: &crate::catalog::IndexMeta,
    id: &str,
    routing: Option<&str>,
) -> Result<u32, crate::error::IndexError> {
    let shards = meta.settings.number_of_shards;
    match routing.filter(|routing| !routing.is_empty()) {
        Some(routing) => Ok(shard_of(routing, shards)),
        None if meta.mappings.routing_required => {
            Err(crate::error::IndexError::routing_missing(&meta.name, id))
        }
        None => Ok(shard_of(id, shards)),
    }
}

/// The shards of an index with `shards` shards that a search's `routing` (comma-separated values) reaches, sorted
/// and without repeats (ADR 0097).
#[must_use]
pub fn search_shards(routing: &str, shards: u32) -> Vec<u32> {
    let mut numbers: Vec<u32> = routing
        .split(',')
        .filter(|value| !value.is_empty())
        .map(|value| shard_of(value, shards))
        .collect();
    numbers.sort_unstable();
    numbers.dedup();
    numbers
}

/// OpenSearch's default `index.number_of_routing_shards`: the largest `shards * 2^n` up to 1024, with `n` at
/// least 1, so the index could be split once.
#[must_use]
pub fn routing_num_shards(shards: u32) -> u32 {
    let shards = shards.max(1);
    let log2_shards = u32::BITS - (shards - 1).leading_zeros();
    let splits = 10_u32.saturating_sub(log2_shards).max(1);
    shards << splits
}

/// OpenSearch's `Murmur3HashFunction.hash(String)`: Murmur3 x86 32-bit, seed 0, over the UTF-16 code units of
/// `routing`, each written low byte first.
#[must_use]
pub fn hash(routing: &str) -> i32 {
    let bytes: Vec<u8> = routing.encode_utf16().flat_map(u16::to_le_bytes).collect();
    i32::from_ne_bytes(murmur3_32(&bytes, 0).to_ne_bytes())
}

/// Murmur3 x86 32-bit (Lucene's `StringHelper.murmurhash3_x86_32`).
fn murmur3_32(data: &[u8], seed: u32) -> u32 {
    const C1: u32 = 0xcc9e_2d51;
    const C2: u32 = 0x1b87_3593;
    let mut h1 = seed;
    let mut blocks = data.chunks_exact(4);
    for block in &mut blocks {
        let mut k1 = u32::from_le_bytes([block[0], block[1], block[2], block[3]]);
        k1 = k1.wrapping_mul(C1).rotate_left(15).wrapping_mul(C2);
        h1 ^= k1;
        h1 = h1.rotate_left(13).wrapping_mul(5).wrapping_add(0xe654_6b64);
    }
    let tail = blocks.remainder();
    if !tail.is_empty() {
        let mut k1 = 0_u32;
        for (shift, byte) in tail.iter().enumerate() {
            k1 |= u32::from(*byte) << (8 * shift);
        }
        h1 ^= k1.wrapping_mul(C1).rotate_left(15).wrapping_mul(C2);
    }
    // The length is the number of bytes hashed; it wraps like Java's int for inputs over 4 GiB.
    h1 ^= u32::try_from(data.len()).unwrap_or(u32::MAX);
    h1 ^= h1 >> 16;
    h1 = h1.wrapping_mul(0x85eb_ca6b);
    h1 ^= h1 >> 13;
    h1 = h1.wrapping_mul(0xc2b2_ae35);
    h1 ^ (h1 >> 16)
}

#[cfg(test)]
mod tests;
