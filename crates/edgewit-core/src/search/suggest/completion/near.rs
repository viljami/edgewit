//! The words that start with something like a prefix, as Lucene's `FuzzyCompletionQuery` finds them: a start of the words is
//! at most some edits from the whole prefix.

use tantivy_fst::Automaton;

use super::Fuzzy;
use crate::completion::BETWEEN;

const SEPARATOR: u32 = BETWEEN as u32;

/// The prefixes to look for, one for each way that their analyzer reads the text.
#[derive(Debug, Clone)]
pub struct Near {
    words: Vec<Word>,
    /// Whether the words may be read after a separator too, as Lucene has them behind a context.
    separated: bool,
    transpositions: bool,
    /// Whether the letters of the prefixes are characters, not bytes.
    characters: bool,
}

#[derive(Debug, Clone)]
struct Word {
    letters: Vec<u32>,
    /// How many of its first letters have no edits.
    exact: usize,
    edits: usize,
}

/// How far a prefix is from the letters read so far.
#[derive(Debug, Clone)]
struct Row {
    read: usize,
    /// The edits from the letters read to each start of the prefix's rest; empty while its first letters are read.
    now: Vec<usize>,
    /// The same without the last letter.
    before: Vec<usize>,
    last: u32,
}

/// What of some words is read.
#[derive(Debug, Clone)]
pub struct Read {
    /// By prefix, and then again for the words after a separator; `None` for one that no words with this start can be near.
    rows: Vec<Option<Row>>,
    /// The bytes of a character that is not whole yet, and how many are missing.
    part: (u32, u32),
}

/// Where a term has got to.
#[derive(Debug, Clone)]
pub enum Place {
    /// This many bytes into the name of the field.
    Name(usize),
    Words(Read),
    /// Near a prefix, whatever follows.
    Near,
    Off,
}

impl Near {
    pub fn new(starts: &[String], separated: bool, fuzzy: &Fuzzy) -> Self {
        let words = starts.iter().map(|start| {
            let letters: Vec<u32> = if fuzzy.unicode_aware {
                start.chars().map(u32::from).collect()
            } else {
                start.bytes().map(u32::from).collect()
            };
            let whole = letters.len();
            if whole <= fuzzy.prefix_length || whole < fuzzy.min_length {
                Word {
                    letters,
                    exact: whole,
                    edits: 0,
                }
            } else {
                Word {
                    letters,
                    exact: fuzzy.prefix_length,
                    edits: fuzzy.edits,
                }
            }
        });
        Self {
            words: words.collect(),
            separated,
            transpositions: fuzzy.transpositions,
            characters: fuzzy.unicode_aware,
        }
    }

    /// Finds the terms that start with `name` and then with words like a prefix.
    pub fn under<'a>(&'a self, name: &'a [u8]) -> Under<'a> {
        Under { near: self, name }
    }

    /// How many letters a prefix and the shortest start of `form` that is near one have in common; `None` when none is.
    pub fn same(&self, form: &str) -> Option<usize> {
        let mut read = self.start();
        let mut length = 0;
        let mut bytes = form.bytes();
        while !self.is_near(&read) {
            read = self.next(&read, bytes.next()?)?;
            length += 1;
        }
        // OpenSearch compares the characters of the prefix with bytes too.
        let start = &form.as_bytes()[..length];
        let common = self.words.iter().map(|word| {
            let pairs = word.letters.iter().zip(start);
            pairs
                .take_while(|(letter, byte)| **letter == u32::from(**byte))
                .count()
        });
        common.max()
    }

    fn start(&self) -> Read {
        let after = |word: &Word| Row::of(word).next(word, SEPARATOR, self.transpositions);
        let after = self.words.iter().filter(|_| self.separated).map(after);
        let rows = self.words.iter().map(|word| Some(Row::of(word)));
        Read {
            rows: rows.chain(after).collect(),
            part: (0, 0),
        }
    }

    fn is_near(&self, read: &Read) -> bool {
        let mut rows = read.rows.iter().zip(self.words.iter().cycle());
        read.part.1 == 0
            && rows.any(|(row, word)| row.as_ref().is_some_and(|row| row.is_near(word)))
    }

    /// After one more `byte`; `None` when no words can be near.
    fn next(&self, read: &Read, byte: u8) -> Option<Read> {
        // The words have ended.
        if byte == 0 {
            return None;
        }
        let letter = if self.characters {
            match whole(read.part, byte) {
                (letter, 0) => letter,
                part => {
                    let rows = read.rows.clone();
                    return Some(Read { rows, part });
                }
            }
        } else {
            u32::from(byte)
        };
        let rows: Vec<Option<Row>> = read
            .rows
            .iter()
            .zip(self.words.iter().cycle())
            .map(|(row, word)| row.as_ref()?.next(word, letter, self.transpositions))
            .collect();
        rows.iter()
            .any(Option::is_some)
            .then_some(Read { rows, part: (0, 0) })
    }
}

/// The character that `byte` goes on with, and how many bytes are missing then.
fn whole((so_far, missing): (u32, u32), byte: u8) -> (u32, u32) {
    let value = u32::from(byte);
    if missing > 0 {
        return (so_far << 6 | value & 0x3f, missing - 1);
    }
    match byte {
        0xf0.. => (value & 0x07, 3),
        0xe0.. => (value & 0x0f, 2),
        0xc0.. => (value & 0x1f, 1),
        _ => (value, 0),
    }
}

impl Row {
    fn of(word: &Word) -> Self {
        Self {
            read: 0,
            now: word.first(0),
            before: Vec::new(),
            last: 0,
        }
    }

    fn is_near(&self, word: &Word) -> bool {
        self.now.last().is_some_and(|edits| *edits <= word.edits)
    }

    fn next(&self, word: &Word, letter: u32, transpositions: bool) -> Option<Self> {
        let read = self.read + 1;
        if self.read < word.exact {
            return (word.letters[self.read] == letter).then(|| Self {
                read,
                now: word.first(read),
                before: Vec::new(),
                last: letter,
            });
        }
        let rest = &word.letters[word.exact..];
        let mut now = Vec::with_capacity(self.now.len());
        now.push(self.now[0] + 1);
        for (at, wanted) in rest.iter().enumerate() {
            let replaced = self.now[at] + usize::from(*wanted != letter);
            let mut edits = replaced.min(self.now[at + 1] + 1).min(now[at] + 1);
            if transpositions
                && at > 0
                && !self.before.is_empty()
                && rest[at - 1] == letter
                && *wanted == self.last
            {
                edits = edits.min(self.before[at - 1] + 1);
            }
            now.push(edits);
        }
        let is_possible = now.iter().any(|edits| *edits <= word.edits);
        is_possible.then(|| Self {
            read,
            now,
            before: self.now.clone(),
            last: letter,
        })
    }
}

impl Word {
    /// The edits from nothing to each start of its rest, once its first letters are `read`.
    fn first(&self, read: usize) -> Vec<usize> {
        if read < self.exact {
            return Vec::new();
        }
        (0..=self.letters.len() - self.exact).collect()
    }
}

/// [`Near`] for the terms of one field.
pub struct Under<'a> {
    near: &'a Near,
    name: &'a [u8],
}

impl Under<'_> {
    fn named(&self, matched: usize) -> Place {
        if matched < self.name.len() {
            Place::Name(matched)
        } else {
            self.placed(self.near.start())
        }
    }

    fn placed(&self, read: Read) -> Place {
        if self.near.is_near(&read) {
            Place::Near
        } else {
            Place::Words(read)
        }
    }
}

impl Automaton for Under<'_> {
    type State = Place;

    fn start(&self) -> Place {
        self.named(0)
    }

    fn is_match(&self, place: &Place) -> bool {
        matches!(place, Place::Near)
    }

    fn can_match(&self, place: &Place) -> bool {
        !matches!(place, Place::Off)
    }

    fn will_always_match(&self, place: &Place) -> bool {
        matches!(place, Place::Near)
    }

    fn accept(&self, place: &Place, byte: u8) -> Place {
        match place {
            Place::Name(matched) if self.name[*matched] == byte => self.named(matched + 1),
            Place::Words(read) => match self.near.next(read, byte) {
                Some(read) => self.placed(read),
                None => Place::Off,
            },
            Place::Near => Place::Near,
            Place::Name(_) | Place::Off => Place::Off,
        }
    }
}

#[cfg(test)]
mod tests;
