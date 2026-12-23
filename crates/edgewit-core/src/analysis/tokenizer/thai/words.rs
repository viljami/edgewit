//! Splits Thai text at the words of ICU's dictionary, the way Java's `BreakIterator` does with its own: the longest word
//! first, and a shorter one when what follows it is no word.
//!
//! `words.txt` is that dictionary as the crate `icu_segmenter_data` 2.4.0 has it, copyright © 2020-2024 Unicode, Inc., under
//! the Unicode licence v3 (`LICENSE-UNICODE` next to it).

use std::sync::LazyLock;

use tantivy_fst::Map;

/// The dictionary as a trie, 132 KB.
static WORDS: LazyLock<Option<Map<Vec<u8>>>> =
    LazyLock::new(|| Map::from_iter(include_str!("words.txt").lines().map(|word| (word, 0))).ok());

/// Where the words of `run` are, one after another. What is in no word goes together, up to the next one.
pub fn split(run: &str) -> Vec<(usize, usize)> {
    let mut words = Vec::new();
    let mut start = 0;
    let mut unknown = 0;
    let mut paths = Paths::new(run);
    while start < run.len() {
        let end = paths.furthest(start);
        if end == start {
            start += run[start..].chars().next().map_or(1, char::len_utf8);
            continue;
        }
        if unknown < start {
            words.push((unknown, start));
        }
        while start < end {
            let next = paths.next[start];
            words.push((start, next));
            start = next;
        }
        unknown = end;
    }
    if unknown < start {
        words.push((unknown, start));
    }
    join_marks(run, &words)
}

/// `words` of `run`, where one that starts with a vowel or tone mark is the end of the one before.
fn join_marks(run: &str, words: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let mut joined: Vec<(usize, usize)> = Vec::with_capacity(words.len());
    for &(start, end) in words {
        match joined.last_mut() {
            Some(last) if run[start..].starts_with(is_mark) => last.1 = end,
            _ => joined.push((start, end)),
        }
    }
    joined
}

/// What stands above or below a letter.
fn is_mark(c: char) -> bool {
    matches!(c, '\u{E31}' | '\u{E34}'..='\u{E3A}' | '\u{E47}'..='\u{E4E}')
}

/// The ways through a run from word to word.
struct Paths<'a> {
    run: &'a str,
    /// Whether words lead to this byte.
    reached: Vec<bool>,
    /// The end of the word at this byte, once chosen.
    next: Vec<usize>,
}

impl<'a> Paths<'a> {
    fn new(run: &'a str) -> Self {
        Self {
            run,
            reached: vec![false; run.len() + 1],
            next: vec![0; run.len() + 1],
        }
    }

    /// How far words lead from `start`; `next` then has the way there.
    fn furthest(&mut self, start: usize) -> usize {
        let mut furthest = start;
        let mut ends = Vec::new();
        self.reached[start] = true;
        let mut at = start;
        while at <= furthest {
            if self.reached[at] {
                let first = ends.len();
                word_ends(&self.run[at..], |length| ends.push((at, at + length)));
                for (_, end) in &ends[first..] {
                    self.reached[*end] = true;
                    furthest = furthest.max(*end);
                }
            }
            at += 1;
        }
        // From the end: a word is on the way when what follows it is. The longest is last.
        let mut leads = vec![false; furthest - start + 1];
        leads[furthest - start] = true;
        for (from, to) in ends.into_iter().rev() {
            if leads[to - start] && !leads[from - start] {
                leads[from - start] = true;
                self.next[from] = to;
            }
        }
        furthest
    }
}

/// Calls `found` with the length of each word that `text` starts with, the shortest first.
fn word_ends(text: &str, mut found: impl FnMut(usize)) {
    let Some(words) = WORDS.as_ref() else {
        return;
    };
    let trie = words.as_fst();
    let mut node = trie.root();
    for (at, byte) in text.bytes().enumerate() {
        let Some(transition) = node.find_input(byte) else {
            return;
        };
        node = trie.node(node.transition_addr(transition));
        if node.is_final() {
            found(at + 1);
        }
    }
}

#[cfg(test)]
mod tests;
