//! What an index keeps of the words that an analyzer gives (ADR 0209): all of them, each one once, their pairs, or their
//! starts.

use super::token::Token;

/// What stands for a word that a filter took out, next to one that it left.
const FILLER: &str = "_";
/// The longest start of a run that is a term of its own.
pub const LONGEST: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kept {
    #[default]
    Words,
    /// Each word with the one after it, as Lucene's `FixedShingleFilter` joins them.
    Pairs,
    /// The first `min` to `max` characters of each word.
    Starts { min: usize, max: usize },
    /// Runs of so many words side by side.
    Shingles(usize),
    /// The first 1 to [`LONGEST`] characters of each run of so many words, and the whole run. The last words of a text
    /// start runs too, with nothing after them.
    ShingleStarts(usize),
}

impl Kept {
    /// Does `with` for what it keeps of the words `tokens` of a text, whose first position after it is `end`.
    pub(super) fn each(self, tokens: Vec<Token>, end: u32, with: impl FnMut(Token)) {
        match self {
            // One by one, as they are many times as large as the text.
            Self::ShingleStarts(size) => {
                let more = u32::try_from(size).unwrap_or(1).saturating_sub(1);
                let runs = shingles(&tokens, end.saturating_add(more), size, "");
                let all = runs.iter().flat_map(|run| {
                    let whole = run.text.chars().count() > LONGEST;
                    starts(run, 1, LONGEST).chain(whole.then(|| run.clone()))
                });
                all.for_each(with);
            }
            _ => self.of(tokens, end).into_iter().for_each(with),
        }
    }

    /// What it keeps of the words `tokens` of a text, whose first position after it is `end`.
    pub(super) fn of(self, tokens: Vec<Token>, end: u32) -> Vec<Token> {
        match self {
            Self::Words => tokens,
            Self::Pairs => pairs(&tokens, end),
            Self::Starts { min, max } => tokens
                .iter()
                .flat_map(|token| starts(token, min, max))
                .collect(),
            Self::Shingles(size) => shingles(&tokens, end, size, ""),
            Self::ShingleStarts(_) => {
                let mut out = Vec::new();
                self.each(tokens, end, |start| out.push(start));
                out
            }
        }
    }
}

fn starts(token: &Token, min: usize, max: usize) -> impl Iterator<Item = Token> + '_ {
    let ends = token.text.char_indices().map(|(at, c)| at + c.len_utf8());
    let ends = ends.take(max).skip(min.saturating_sub(1));
    ends.map(|end| Token {
        text: token.text[..end].to_owned(),
        frequency: 1,
        ..token.clone()
    })
}

/// Each word of `tokens` with those that may come right after it. One before a gap has a filler after it.
#[must_use]
pub fn pairs(tokens: &[Token], end: u32) -> Vec<Token> {
    shingles(tokens, end, 2, FILLER)
}

/// The runs of `size` words side by side in `tokens`, words of a text whose first position after it is `end`, as Lucene's
/// `FixedShingleFilter` joins them: with `filler` where a word is missing, and a run for each choice of synonyms.
#[must_use]
pub fn shingles(tokens: &[Token], end: u32, size: usize, filler: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut runs = Runs {
        tokens,
        missing: tokens.last().map_or(0, |last| {
            end.saturating_sub(last.position.saturating_add(1))
        }),
        size,
        filler,
        run: Vec::new(),
        first: 0,
        left: 0,
        out: &mut out,
    };
    for first in 0..tokens.len() {
        runs.left = MOST;
        runs.first = first;
        runs.from(first, 1);
    }
    out
}

/// How many runs may start at one word. OpenSearch refuses a text with about 1,000.
const MOST: usize = 1000;

struct Runs<'a> {
    tokens: &'a [Token],
    /// How many words are missing after the last one.
    missing: u32,
    size: usize,
    filler: &'a str,
    /// The words of the run so far.
    run: Vec<&'a str>,
    /// The place of its first word in `tokens`.
    first: usize,
    left: usize,
    out: &'a mut Vec<Token>,
}

impl Runs<'_> {
    /// Adds the runs that go on with the word `at`, the `count`th of each.
    fn from(&mut self, at: usize, count: usize) {
        let token = &self.tokens[at];
        self.run.push(&token.text);
        self.after(at, count);
        self.run.pop();
    }

    fn after(&mut self, at: usize, count: usize) {
        let token = &self.tokens[at];
        if count == self.size {
            return self.add(token.end);
        }
        let next = token.position.saturating_add(token.length.max(1));
        let rest = self.tokens[at + 1..].iter();
        let Some(next) = rest.take(MOST).position(|token| token.position >= next) else {
            let missing = usize::try_from(self.missing).unwrap_or(usize::MAX);
            if count.saturating_add(missing) >= self.size {
                self.fill(self.size - count, |runs| runs.add(token.end));
            }
            return;
        };
        let next = at + 1 + next;
        let position = self.tokens[next].position;
        let same = self.tokens[next..].iter();
        let same = same.take_while(|token| token.position == position).count();
        for at in next..next + same {
            // How far it is from the word before it in the text, which for a synonym is no step.
            let step = position.saturating_sub(self.tokens[at - 1].position);
            let gap = usize::try_from(step.saturating_sub(1)).unwrap_or(usize::MAX);
            if count.saturating_add(gap) >= self.size {
                self.fill(self.size - count, |runs| runs.add(token.end));
            } else {
                self.fill(gap, |runs| runs.from(at, count + gap + 1));
            }
        }
    }

    /// Does `then` with `gap` fillers more in the run.
    fn fill(&mut self, gap: usize, then: impl FnOnce(&mut Self)) {
        let length = self.run.len();
        self.run.resize(length + gap, self.filler);
        then(self);
        self.run.truncate(length);
    }

    /// Adds the run, whose last word ends at `end`.
    fn add(&mut self, end: usize) {
        if self.left > 0 {
            self.left -= 1;
            self.out.push(Token {
                text: self.run.join(" "),
                kind: "shingle",
                end,
                length: 1,
                ..self.tokens[self.first].clone()
            });
        }
    }
}

#[cfg(test)]
mod tests;
