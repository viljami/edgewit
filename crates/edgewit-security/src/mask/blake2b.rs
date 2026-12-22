//! `BLAKE2b` (RFC 7693) with a 16-byte salt or personalization, as the plugin's default masking hash takes them. The
//! `RustCrypto` `blake2` crate is not in the tree; the function is small enough to keep here.

/// The initialization vector, SHA-512's.
const IV: [u64; 8] = [
    0x6a09_e667_f3bc_c908,
    0xbb67_ae85_84ca_a73b,
    0x3c6e_f372_fe94_f82b,
    0xa54f_f53a_5f1d_36f1,
    0x510e_527f_ade6_82d1,
    0x9b05_688c_2b3e_6c1f,
    0x1f83_d9ab_fb41_bd6b,
    0x5be0_cd19_137e_2179,
];

/// The message word order of each of the 12 rounds.
const SIGMA: [[usize; 16]; 12] = [
    [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
    [14, 10, 4, 8, 9, 15, 13, 6, 1, 12, 0, 2, 11, 7, 5, 3],
    [11, 8, 12, 0, 5, 2, 15, 13, 10, 14, 3, 6, 7, 1, 9, 4],
    [7, 9, 3, 1, 13, 12, 11, 14, 2, 6, 5, 10, 4, 0, 15, 8],
    [9, 0, 5, 7, 2, 4, 10, 15, 14, 1, 11, 12, 6, 8, 3, 13],
    [2, 12, 6, 10, 0, 11, 8, 3, 4, 13, 7, 5, 15, 14, 1, 9],
    [12, 5, 1, 15, 14, 13, 4, 10, 0, 7, 6, 3, 9, 2, 8, 11],
    [13, 11, 7, 14, 12, 1, 3, 9, 5, 0, 15, 4, 8, 6, 2, 10],
    [6, 15, 14, 9, 11, 3, 0, 8, 12, 2, 13, 7, 1, 4, 10, 5],
    [10, 2, 8, 4, 7, 6, 1, 5, 15, 11, 9, 14, 3, 12, 13, 0],
    [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
    [14, 10, 4, 8, 9, 15, 13, 6, 1, 12, 0, 2, 11, 7, 5, 3],
];

/// The 32-byte `BLAKE2b` digest of `input`, unkeyed, with `salt` and `personal` in its parameter block.
#[must_use]
pub fn hash256(input: &[u8], salt: &[u8; 16], personal: &[u8; 16]) -> [u8; 32] {
    let mut state = IV;
    // Digest length 32, no key, fanout 1, depth 1.
    state[0] ^= 0x0101_0020;
    state[4] ^= word(&salt[..8]);
    state[5] ^= word(&salt[8..]);
    state[6] ^= word(&personal[..8]);
    state[7] ^= word(&personal[8..]);
    // The byte counter's high word stays 0: no input reaches 2^64 bytes.
    let mut counter: u64 = 0;
    let mut blocks = input.chunks(128).peekable();
    if blocks.peek().is_none() {
        compress(&mut state, &[0; 128], 0, true);
    }
    while let Some(chunk) = blocks.next() {
        let mut block = [0_u8; 128];
        block[..chunk.len()].copy_from_slice(chunk);
        counter += u64::try_from(chunk.len()).unwrap_or(u64::MAX);
        compress(&mut state, &block, counter, blocks.peek().is_none());
    }
    let mut out = [0_u8; 32];
    for (bytes, value) in out.chunks_mut(8).zip(state) {
        bytes.copy_from_slice(&value.to_le_bytes());
    }
    out
}

fn word(bytes: &[u8]) -> u64 {
    let mut array = [0_u8; 8];
    array.copy_from_slice(bytes);
    u64::from_le_bytes(array)
}

fn compress(state: &mut [u64; 8], block: &[u8; 128], counter: u64, last: bool) {
    let words: Vec<u64> = block.chunks(8).map(word).collect();
    let mut work = [0_u64; 16];
    work[..8].copy_from_slice(state);
    work[8..].copy_from_slice(&IV);
    work[12] ^= counter;
    if last {
        work[14] = !work[14];
    }
    for order in &SIGMA {
        let message = |at: usize| (words[order[2 * at]], words[order[2 * at + 1]]);
        mix(&mut work, [0, 4, 8, 12], message(0));
        mix(&mut work, [1, 5, 9, 13], message(1));
        mix(&mut work, [2, 6, 10, 14], message(2));
        mix(&mut work, [3, 7, 11, 15], message(3));
        mix(&mut work, [0, 5, 10, 15], message(4));
        mix(&mut work, [1, 6, 11, 12], message(5));
        mix(&mut work, [2, 7, 8, 13], message(6));
        mix(&mut work, [3, 4, 9, 14], message(7));
    }
    for (at, value) in state.iter_mut().enumerate() {
        *value ^= work[at] ^ work[at + 8];
    }
}

/// RFC 7693's mixing function G on the words at `at` of `work`, with the message words `input`.
fn mix(work: &mut [u64; 16], at: [usize; 4], input: (u64, u64)) {
    let [first, second, third, fourth] = at;
    work[first] = work[first].wrapping_add(work[second]).wrapping_add(input.0);
    work[fourth] = (work[fourth] ^ work[first]).rotate_right(32);
    work[third] = work[third].wrapping_add(work[fourth]);
    work[second] = (work[second] ^ work[third]).rotate_right(24);
    work[first] = work[first].wrapping_add(work[second]).wrapping_add(input.1);
    work[fourth] = (work[fourth] ^ work[first]).rotate_right(16);
    work[third] = work[third].wrapping_add(work[fourth]);
    work[second] = (work[second] ^ work[third]).rotate_right(63);
}

#[cfg(test)]
mod tests;
