//! `type: plain`: the fragments of Lucene's older `Highlighter`. It cuts each value by itself, at the first word after
//! every so many characters, and takes the fragments with the most different words of the query first.

use std::collections::HashSet;

use super::{
    marker::Token,
    options::{FieldOptions, Fragmenter},
    shown::{Texts, escaped},
    terms::Matcher,
};

/// More tokens than these at one place in the text are not looked at.
const AT_ONE_PLACE: usize = 50;

/// A fragment, with the number of different words in it.
struct Fragment {
    text: String,
    score: usize,
}

/// Tokens that overlap.
#[derive(Default)]
struct Group {
    count: usize,
    end: usize,
    /// The part of the text to add at once: that of the tokens that are found, or of the first one.
    shown: (usize, usize),
    is_marked: bool,
}

/// The fragments of `texts` that `matchers` find words in. Each value has its own `tokens`.
pub(super) fn fragments(
    texts: &Texts,
    tokens: &[Vec<Token<'_>>],
    matchers: &[&Matcher],
    (options, html): (&FieldOptions, bool),
) -> Vec<String> {
    let is_cut = options.number_of_fragments != 0;
    let most = usize::try_from(options.number_of_fragments.max(1)).unwrap_or(1);
    let mut found = Vec::new();
    for (value, (text, tokens)) in texts.units.iter().zip(tokens).enumerate() {
        let cutter = Cutter {
            text,
            unit: &|at| texts.unit(value, at),
            tokens,
            options,
            html,
        };
        let mut fragments = cutter.fragments(&Scores::of(matchers, tokens));
        fragments.sort_by_key(|fragment| std::cmp::Reverse(fragment.score));
        fragments.truncate(most);
        fragments.retain(|fragment| fragment.score > 0);
        found.extend(fragments);
    }
    if options.by_score {
        found.sort_by_key(|fragment| std::cmp::Reverse(fragment.score));
    }
    if is_cut || texts.units.len() < 2 {
        found.truncate(most);
    }
    found.into_iter().map(|fragment| fragment.text).collect()
}

/// The start of `text` up to the end of the last of its `tokens` that is within `size`.
pub(super) fn beginning(text: &str, tokens: &[Token<'_>], size: i32) -> Option<String> {
    let size = usize::try_from(size).ok()?;
    let texts = Texts::of(&[text.into()]);
    let ends = tokens.iter().map(|token| texts.unit(0, token.end));
    let end = ends
        .take_while(|end| *end <= size)
        .last()
        .filter(|end| *end > 0)?;
    Some(String::from_utf16_lossy(&texts.units[0][..end]))
}

/// Which tokens of a value are found, and where those are that stand near each other.
struct Scores {
    is_found: Vec<bool>,
    /// The positions of the first and the last word of each place, with what looks for them.
    places: Vec<(usize, usize, Matcher)>,
}

impl Scores {
    fn of(matchers: &[&Matcher], tokens: &[Token<'_>]) -> Self {
        let mut is_found = vec![false; tokens.len()];
        let mut places = Vec::new();
        for &matcher in matchers {
            if let Some(word) = matcher.word() {
                for (token, is_found) in tokens.iter().zip(&mut is_found) {
                    *is_found |= word.is(&token.text);
                }
                continue;
            }
            let matcher = matcher
                .without_start(tokens)
                .unwrap_or_else(|| matcher.clone());
            matcher.places(tokens, &mut |place| {
                // Every one of the words is marked that is within the place, whether it is what makes it one or not.
                let first = tokens.partition_point(|token| token.position < place.first);
                let within = tokens.iter().enumerate().skip(first);
                for (at, token) in within.take_while(|(_, token)| token.position <= place.last) {
                    is_found[at] |= matcher.has(&token.text);
                }
                places.push((place.first, place.last, matcher.clone()));
            });
        }
        Self { is_found, places }
    }

    /// The last position of the words near each other that begin at `position` with `word`.
    fn last(&self, position: usize, word: &str) -> Option<usize> {
        let mut places = self.places.iter();
        let place = places.find(|(first, _, matcher)| *first == position && matcher.has(word));
        place.map(|(_, last, _)| *last)
    }
}

/// Cuts one value.
struct Cutter<'a> {
    text: &'a [u16],
    /// The unit at a byte of the value.
    unit: &'a dyn Fn(usize) -> usize,
    tokens: &'a [Token<'a>],
    options: &'a FieldOptions,
    html: bool,
}

impl Cutter<'_> {
    fn fragments(&self, scores: &Scores) -> Vec<Fragment> {
        let mut done = Vec::new();
        let mut words = HashSet::new();
        let mut out = String::new();
        let mut shown = 0;
        let mut group = Group::default();
        let mut near = Near::default();
        let mut last = 0;
        for (token, &is_found) in self.tokens.iter().zip(&scores.is_found) {
            let (start, end) = ((self.unit)(token.start), (self.unit)(token.end));
            if group.count > 0 && start >= group.end {
                self.add(&mut out, &mut shown, &group);
                group = Group::default();
                near.moved += token.position - last;
                if self.is_new(end, done.len() + 1, &mut near, |position| {
                    scores.last(position, &token.text)
                }) {
                    done.push(Fragment {
                        text: std::mem::take(&mut out),
                        score: words.len(),
                    });
                    words.clear();
                }
            }
            last = token.position;
            if is_found {
                words.insert(token.text.as_ref());
            }
            group.add((start, end), is_found);
        }
        if group.count > 0 {
            self.add(&mut out, &mut shown, &group);
        }
        out.push_str(&self.piece(shown, self.text.len()));
        done.push(Fragment {
            text: out,
            score: words.len(),
        });
        done
    }

    /// Whether a new fragment begins before a token that ends at `end`, the last one being number `number`.
    fn is_new(
        &self,
        end: usize,
        number: usize,
        near: &mut Near,
        until: impl Fn(usize) -> Option<usize>,
    ) -> bool {
        if self.options.number_of_fragments == 0 {
            return false;
        }
        let size = usize::try_from(self.options.fragment_size).unwrap_or(0);
        let is_long = end >= size.saturating_mul(number);
        if self.options.fragmenter == Fragmenter::Simple {
            return is_long;
        }
        // As in Lucene, the first token of a value does not count: a phrase is taken for one a word later.
        let Some(position) = near.moved.checked_sub(1) else {
            return false;
        };
        if near.until.is_some_and(|until| until > position) {
            return false;
        }
        near.until = until(position).map(|last| last + 1);
        is_long && self.text.len().saturating_sub(end) >= size / 2
    }

    /// Adds the text up to the end of `group` to `out`, from `shown` on.
    fn add(&self, out: &mut String, shown: &mut usize, group: &Group) {
        let (start, end) = group.shown;
        if start > *shown {
            out.push_str(&self.piece(*shown, start));
        }
        let piece = self.piece(start, end);
        if group.is_marked {
            out.extend([&*self.options.pre_tag, &piece, &self.options.post_tag]);
        } else {
            out.push_str(&piece);
        }
        *shown = end.max(*shown);
    }

    fn piece(&self, start: usize, end: usize) -> String {
        let piece = String::from_utf16_lossy(&self.text[start..end]);
        if self.html { escaped(&piece) } else { piece }
    }
}

/// The words near each other that are not to be cut.
#[derive(Default)]
struct Near {
    /// How many positions the tokens are after the first one.
    moved: usize,
    /// The position after them.
    until: Option<usize>,
}

impl Group {
    fn add(&mut self, (start, end): (usize, usize), is_found: bool) {
        if self.count == AT_ONE_PLACE {
            return;
        }
        if self.count == 0 || is_found && !self.is_marked {
            self.shown = (start, end);
        } else if is_found {
            self.shown = (self.shown.0.min(start), self.shown.1.max(end));
        }
        self.end = self.end.max(end);
        self.is_marked |= is_found;
        self.count += 1;
    }
}
