//! A word in pieces, from the left.

use std::ops::Range;

/// The longest pieces of `word` that `find` knows, each with its place in the word. A piece that does not start the word
/// has `prefix` before it. `None` when a part of the word is in no piece, or when it has more than `most` characters.
#[must_use]
pub fn cut<T>(
    word: &str,
    prefix: &str,
    most: usize,
    find: impl Fn(&str) -> Option<T>,
) -> Option<Vec<(Range<usize>, T)>> {
    if word.chars().count() > most {
        return None;
    }
    let mut pieces = Vec::new();
    let mut start = 0;
    while start < word.len() {
        let before = if start == 0 { "" } else { prefix };
        let rest = format!("{before}{}", &word[start..]);
        let ends = word[start..]
            .char_indices()
            .map(|(at, char)| at + char.len_utf8());
        let (length, found) = ends
            .rev()
            .find_map(|end| find(&rest[..before.len() + end]).map(|found| (end, found)))?;
        pieces.push((start..start + length, found));
        start += length;
    }
    Some(pieces)
}

#[cfg(test)]
mod tests;
