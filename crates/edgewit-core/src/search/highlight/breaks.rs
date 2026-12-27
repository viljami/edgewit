//! Where a sentence and a word of a text end, as Java's `BreakIterator` says, which OpenSearch cuts its fragments with
//! ([`super::fragments`], ADR 0294).
//!
//! Java's rules are older than Unicode's (UAX 29) and differ from them: `3.5` is a word, `e.g. the` stays in its sentence,
//! and two spaces after a full stop end one also before a small letter. The tables here were learned from what Java
//! answers for every text of up to three classes of characters, and are checked against its answers for random texts.

mod classes;
mod sentence;
mod word;

/// A text as Java counts it, in UTF-16 units.
pub(super) type Units = [u16];

/// What the text up to a character says of a break after that character.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// There can be one here.
    Ends,
    /// There is one here if what follows says so.
    Marks,
    /// What follows decides on the one that was marked.
    Waits,
}

/// The rules of one kind of break.
///
/// The class of the character that is read gives the next state in the row of the current one. `.` ends the text at the
/// last place where it could end, and `!` at the marked one.
struct Rules {
    class: fn(char) -> usize,
    rows: &'static [(Kind, &'static [u8])],
    /// A place at the given one or before it from where to read, so as not to read the text from its start.
    start: fn(&Units, usize) -> usize,
}

/// What a text is cut into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Breaks {
    Sentence,
    Word,
}

/// The breaks of a text.
///
/// Like Java's, it remembers the last one and reads on from there. For sentences this can change what it finds after it,
/// because Java's rules do not find the same breaks from every place.
pub(super) struct Iter<'a> {
    text: &'a Units,
    rules: &'static Rules,
    known: Option<usize>,
}

impl<'a> Iter<'a> {
    pub fn of(breaks: Breaks, text: &'a Units) -> Self {
        let rules = match breaks {
            Breaks::Sentence => &sentence::RULES,
            Breaks::Word => &word::RULES,
        };
        Self {
            text,
            rules,
            known: None,
        }
    }

    /// The first break after `offset`; `None` at the end of the text.
    pub fn following(&mut self, offset: usize) -> Option<usize> {
        let found = (offset < self.text.len()).then(|| {
            let mut at = self.before(offset);
            while at <= offset {
                at = self.rules.next(self.text, at);
            }
            at
        });
        self.known = found;
        found
    }

    /// The last break before `offset`; `None` at the start of the text.
    pub fn preceding(&mut self, offset: usize) -> Option<usize> {
        if offset == 0 {
            return None;
        }
        let mut last = self.before(offset);
        let mut at = last;
        while at < offset {
            last = at;
            at = self.rules.next(self.text, at);
        }
        self.known = Some(last);
        self.known
    }

    /// Where to read from to find the breaks around `offset`.
    fn before(&self, offset: usize) -> usize {
        match self.known {
            Some(known) if known < offset => known,
            _ if offset == 0 => 0,
            _ => (self.rules.start)(self.text, offset),
        }
    }
}

impl Rules {
    /// The end of the part that starts at `start`, which is before the end of `text`.
    fn next(&self, text: &Units, start: usize) -> usize {
        let (mut state, mut at) = (0, start);
        // A part has one character at least.
        let mut end = after(text, start).map_or(start, |c| start + c.len_utf16());
        let mut marked = None;
        while let Some(c) = after(text, at) {
            match self.rows[state].1[(self.class)(c)] {
                b'.' => return end,
                b'!' => return marked.unwrap_or(end),
                next => state = usize::from(next - b'a'),
            }
            at += c.len_utf16();
            match self.rows[state].0 {
                Kind::Ends => end = at,
                Kind::Marks => marked = Some(at),
                Kind::Waits => {}
            }
        }
        marked.filter(|marked| *marked == at).unwrap_or(end)
    }
}

/// The character at `at`; half of a pair counts as one that is not a letter.
fn after(text: &Units, at: usize) -> Option<char> {
    let mut found = char::decode_utf16(text[at..].iter().copied().take(2));
    found
        .next()
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
}

/// The character that ends at `at`.
fn before(text: &Units, at: usize) -> Option<char> {
    let pair = at.checked_sub(2).and_then(|from| after(text, from));
    pair.filter(|c| c.len_utf16() == 2)
        .or_else(|| after(text, at.checked_sub(1)?))
}

#[cfg(test)]
mod tests;
