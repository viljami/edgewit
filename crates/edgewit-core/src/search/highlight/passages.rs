//! The parts of a field's values to show as fragments, chosen as Lucene's `UnifiedHighlighter` and OpenSearch's
//! `BoundedBreakIteratorScanner` choose them: whole sentences around the words that are found, as many as fit a
//! fragment, and of those the ones with the best scores. Places are in UTF-16 units, as in Java.

use num_traits::AsPrimitive;

use super::breaks::{Breaks, Iter};

/// A word that is found in a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Word {
    pub value: usize,
    pub start: usize,
    pub end: usize,
    /// Which of the words that the query looks for it is.
    pub term: usize,
    /// How often that one is in the field.
    pub count: i32,
}

/// A part of a value.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Passage {
    pub value: usize,
    pub start: usize,
    pub end: usize,
    pub score: f32,
    pub words: Vec<Word>,
}

/// Where fragments begin and end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Cut {
    /// With the value.
    Value,
    /// With a word, or a sentence of any length.
    At(Breaks),
    /// With a sentence, or with a word when it is longer than this.
    Sentences(usize),
}

/// The passages of `values` with `words` in them, which are in the order of their places: the best `most`, in the order
/// of their places too.
pub(super) fn of(values: &[Vec<u16>], words: &[Word], cut: Cut, most: usize) -> Vec<Passage> {
    let mut found: Vec<Passage> = Vec::new();
    let mut cutter: Option<Cutter<'_>> = None;
    for &word in words {
        match found.last_mut() {
            Some(last) if last.value == word.value && word.start < last.end => {
                last.words.push(word);
            }
            last => {
                if last.is_none_or(|last| last.value != word.value) {
                    cutter = None;
                }
                let cutter = cutter.get_or_insert_with(|| Cutter::of(cut, &values[word.value]));
                let (start, end) = cutter.around(word.start);
                found.push(Passage {
                    value: word.value,
                    start,
                    end,
                    score: 0.0,
                    words: vec![word],
                });
            }
        }
    }
    let starts: Vec<usize> = starts(values);
    let length = starts.last().map_or(0, |end| end.saturating_sub(1));
    for passage in &mut found {
        passage.score = score(passage, starts[passage.value] + passage.start, length);
    }
    if found.len() > most {
        // Of two with one score, the later one stays.
        let mut best: Vec<usize> = (0..found.len()).collect();
        best.sort_by(|a, b| found[*b].score.total_cmp(&found[*a].score).then(b.cmp(a)));
        best.truncate(most);
        let mut at = 0;
        found.retain(|_| {
            at += 1;
            best.contains(&(at - 1))
        });
    }
    found
}

/// The start of a value that is shown when nothing is found: up to the end of the word that `size` is in.
pub(super) fn beginning(values: &[Vec<u16>], size: usize) -> Option<Passage> {
    let (value, text) = values
        .iter()
        .enumerate()
        .find(|(_, text)| !text.is_empty())?;
    let end = if size < text.len() {
        Iter::of(Breaks::Word, text).following(size)
    } else {
        None
    };
    Some(Passage {
        value,
        start: 0,
        end: end.unwrap_or(text.len()),
        score: 0.0,
        words: Vec::new(),
    })
}

/// Where each value begins in all of them, with one unit between two, and where one after the last would.
fn starts(values: &[Vec<u16>]) -> Vec<usize> {
    let mut at = 0;
    let mut starts = vec![0];
    for value in values {
        at += value.len() + 1;
        starts.push(at);
    }
    starts
}

/// `BoundedBreakIteratorScanner`: finds the passages of one value, from its start to its end.
struct Cutter<'a> {
    text: &'a [u16],
    cut: Cut,
    breaks: Iter<'a>,
    words: Iter<'a>,
    /// The sentences of the last passage, which has several parts when it is longer than a fragment, and the end of the
    /// last part.
    window: Option<(usize, usize)>,
    end: usize,
}

impl<'a> Cutter<'a> {
    fn of(cut: Cut, text: &'a [u16]) -> Self {
        let breaks = match cut {
            Cut::At(breaks) => breaks,
            Cut::Value | Cut::Sentences(_) => Breaks::Sentence,
        };
        Self {
            text,
            cut,
            breaks: Iter::of(breaks, text),
            words: Iter::of(Breaks::Word, text),
            window: None,
            end: 0,
        }
    }

    /// The passage around the word that starts at `at`.
    fn around(&mut self, at: usize) -> (usize, usize) {
        let size = match self.cut {
            Cut::Value => return (0, self.text.len()),
            Cut::At(_) => return self.part(at),
            Cut::Sentences(size) => size,
        };
        let offset = at + 1;
        let (mut start, window) = match self.window {
            Some((from, to)) if offset > from && offset < to => (self.end, (from, to)),
            _ => {
                let window = self.sentences(at, size);
                (window.0, window)
            }
        };
        let mut end = window.1;
        if end - start > size {
            // First to the left of the word, then to its right with what is left.
            if let Some(from) = offset.checked_sub(size)
                && from > start
            {
                start = start.max(self.words.preceding(from).unwrap_or(0));
            }
            let to = offset + size.saturating_sub(offset - start);
            if to < window.1 {
                end = window.1.min(self.words.following(to).unwrap_or(0));
            }
        }
        (self.window, self.end) = (Some(window), end);
        (start, end)
    }

    /// The sentence around `at`, and those after it that fit `size` with it.
    fn sentences(&mut self, at: usize, size: usize) -> (usize, usize) {
        let (start, mut end) = self.part(at);
        while end - start < size {
            match self.breaks.following(end) {
                Some(next) if next - start <= size => end = next,
                _ => break,
            }
        }
        (start, end)
    }

    /// The part between two breaks around `at`.
    fn part(&mut self, at: usize) -> (usize, usize) {
        let start = self.breaks.preceding(at + 1).unwrap_or(0);
        let end = self.breaks.following(at).unwrap_or(self.text.len());
        (start, end)
    }
}

/// Lucene's `PassageScorer`: BM25 with the passages for documents. `start` is where `passage` begins in all the values,
/// and `length` how long they are together.
fn score(passage: &Passage, start: usize, length: usize) -> f32 {
    const K1: f32 = 1.2;
    const B: f32 = 0.75;
    /// The length of a passage as others are, and what one after which the place in the text counts little.
    const PIVOT: f32 = 87.0;

    let mut terms: Vec<(Word, i32)> = Vec::new();
    for word in &passage.words {
        match terms.iter_mut().find(|(other, _)| other.term == word.term) {
            Some((_, here)) => *here += 1,
            None => terms.push((*word, 1)),
        }
    }
    let size = |units: usize| -> f32 { units.as_() };
    let long: f32 = size(passage.end - passage.start) / PIVOT;
    let norm = K1 * ((1.0 - B) + B * long);
    let passages = f64::from(1.0 + size(length) / PIVOT);
    let of_terms = terms.into_iter().map(|(word, here)| {
        let rare = (1.0 + (passages + 0.5) / (f64::from(word.count) + 0.5)).ln();
        let weight = (K1 + 1.0) * AsPrimitive::<f32>::as_(rare);
        let here: f32 = here.as_();
        f64::from(here / (here + norm) * weight)
    });
    let sum: f64 = of_terms.sum();
    let early: f32 = f64::from(PIVOT + size(start)).ln().as_();
    (sum * f64::from(1.0 + 1.0 / early)).as_()
}
