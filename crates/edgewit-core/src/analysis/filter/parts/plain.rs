//! `word_delimiter`, after Lucene 10.6's `WordDelimiterFilter`: the parts of a word one after another, and joined ones at
//! the position of their last part.

use super::{Cut, Part, Parts, Places, Rule};
use crate::analysis::token::{Step, Token, Tokens};

/// Parts to be joined.
#[derive(Default)]
struct Joined {
    text: String,
    start: usize,
    end: usize,
    kind: u8,
    count: usize,
}

impl Joined {
    fn add(&mut self, cut: &Cut<'_>, part: Part) {
        if self.count == 0 {
            self.start = part.start;
        }
        self.text.push_str(cut.text(part));
        self.end = part.end;
        self.count += 1;
    }
}

/// The positions between tokens as the filter counts them.
struct Counter {
    /// Those not given to a token yet.
    pending: u32,
    has_output: bool,
    /// Whether a token came after the word itself.
    follows: bool,
}

impl Counter {
    fn step(&mut self, joined: bool) -> u32 {
        let pending = self.pending;
        if self.has_output {
            self.pending = 0;
            return if joined { 0 } else { pending.max(1) };
        }
        self.has_output = true;
        if !self.follows {
            self.follows = true;
            return 0;
        }
        self.pending = 0;
        pending.max(1)
    }
}

/// One word being cut.
struct Word<'a, 'w> {
    parts: &'a Parts,
    cut: &'a Cut<'w>,
    token: &'a Token,
    places: Option<Places>,
    found: Vec<Step>,
}

impl Word<'_, '_> {
    /// A token of `text`, at the characters `start` to `end` of the word.
    fn push(&mut self, step: u32, text: &str, start: usize, end: usize) {
        let (start, end) = match &self.places {
            Some(places) => (places.at(start), places.at(end)),
            None => (self.token.start, self.token.end),
        };
        self.found.push((
            step,
            Token {
                text: text.to_owned(),
                position: 0,
                start,
                end,
                kind: self.token.kind,
                length: 1,
                keyword: false,
            },
        ));
    }

    fn join(&mut self, counter: &mut Counter, joined: &Joined) {
        let step = counter.step(true);
        self.push(step, &joined.text, joined.start, joined.end);
        counter.pending = 0;
    }

    /// Writes `joined` unless its only part is a token already.
    fn flush(&mut self, counter: &mut Counter, joined: &mut Joined, last: &mut usize) {
        let joined = std::mem::take(joined);
        if joined.count == 0 {
            return;
        }
        *last = joined.count;
        if joined.count != 1 || !self.parts.makes(joined.kind) {
            self.join(counter, &joined);
        }
    }

    fn run(&mut self, counter: &mut Counter, parts: &[Part]) {
        let mut like = Joined::default();
        let mut all = Joined::default();
        let mut last = 0;
        for part in parts {
            if like.count > 0 && like.kind & part.kind == 0 {
                self.flush(counter, &mut like, &mut last);
                counter.has_output = false;
            }
            if self.parts.joins(part.kind) {
                if like.count == 0 {
                    like.kind = part.kind;
                }
                like.add(self.cut, *part);
            }
            if self.parts.has(Rule::JoinAll) {
                all.add(self.cut, *part);
            }
            if self.parts.makes(part.kind) {
                let step = counter.step(false);
                self.push(step, self.cut.text(*part), part.start, part.end);
            }
        }
        self.flush(counter, &mut like, &mut last);
        if all.count > last {
            self.join(counter, &all);
        }
        self.found
            .sort_by(|(a_step, a), (b_step, b)| (a.start, b_step).cmp(&(b.start, a_step)));
    }
}

pub fn apply(tokens: &mut Tokens<'_>, parts: &Parts) {
    let (steps, after) = tokens.take();
    let mut found: Vec<Step> = Vec::with_capacity(steps.len());
    let mut first = true;
    let mut pending = 0;
    for (step, token) in steps {
        if tokens.budget.is_spent() {
            break;
        }
        pending += step;
        let cut = parts.cut(&token.text);
        let cuts = cut.parts();
        if cuts.first().is_some_and(|part| cut.is_whole(*part))
            || parts.protected.contains(&token.text)
        {
            first = false;
            found.push((std::mem::take(&mut pending), token));
            continue;
        }
        let original = parts.has(Rule::Original);
        if cuts.is_empty() && !original {
            if step == 1 && !first {
                pending -= 1;
            }
            continue;
        }
        if original {
            first = false;
            found.push((std::mem::take(&mut pending), token.clone()));
        }
        let mut counter = Counter {
            pending,
            has_output: false,
            follows: !original,
        };
        let mut word = Word {
            parts,
            cut: &cut,
            token: &token,
            places: Places::of(&cut, &token, tokens.text),
            found: Vec::new(),
        };
        if let Some(part) = cuts.first().filter(|part| cut.is_single(**part)) {
            let step = counter.step(false);
            word.push(step, cut.text(*part), part.start, part.end);
            if word.places.is_none()
                && let Some((_, single)) = word.found.last_mut()
                && let Some(start) = cut.start_in(*part, &tokens.text[token.start..token.end])
            {
                single.start += start;
            }
        } else {
            word.run(&mut counter, &cuts);
        }
        for (mut step, part) in word.found {
            if first && step == 0 {
                step = 1;
            }
            first = false;
            tokens.budget.spend(part.text.len());
            found.push((step, part));
        }
        pending = counter.pending;
    }
    tokens.put(found, after);
}
