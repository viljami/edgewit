//! `CHECKSHARPS`: a German word in capitals has `SS` for `ß`.

use crate::case::units;

/// After so many `ss` the rest of the word stays as it is.
const MOST: usize = 5;

/// `word` with each `ss` as it is or as `ß`, in every combination but the one that is `word`.
pub fn variants(word: &[u16]) -> Vec<Vec<u16>> {
    let mut all = endings(word, 0).unwrap_or_default();
    all.retain(|variant| variant != word);
    all
}

/// The ways to write `rest`, which comes after `before` times `ss`; `None` when there is only one.
fn endings(rest: &[u16], before: usize) -> Option<Vec<Vec<u16>>> {
    if before > MOST {
        return Some(vec![rest.to_vec()]);
    }
    let double = units("ss");
    let at = rest.windows(2).position(|pair| pair == double)?;
    let (start, tail) = (&rest[..at], &rest[at + 2..]);
    let tails = endings(tail, before + 1).unwrap_or_else(|| vec![tail.to_vec()]);
    let sharp = units("ß");
    let written = tails.iter().flat_map(|tail| {
        [
            [start, &double, tail].concat(),
            [start, &sharp, tail].concat(),
        ]
    });
    Some(written.collect())
}
