//! Texts as `bert-base-uncased` and `bert-base-multilingual-uncased` read them: in lower case, without accents, and in pieces
//! of their vocabulary. Each piece has a weight, which is higher the fewer texts have it.
//!
//! The vocabularies are Google's, and the weights are those of OpenSearch's analyzers `bert-uncased` and `mbert-uncased`,
//! all under the Apache licence 2.0. `bert/extract.py` made the files from those of OpenSearch.
//! <https://docs.opensearch.org/3.10/analyzers/language-analyzers/index/>

use std::{collections::HashMap, io::Read, ops::Range, sync::LazyLock};

use flate2::read::ZlibDecoder;
use unicode_normalization::UnicodeNormalization;

use crate::{
    chars::{ACCENTS, CONTROL, is_ideograph, is_punctuation},
    pieces::cut,
};

/// What stands for a word that has a part which is in no piece.
const UNKNOWN: &str = "[UNK]";
/// What the model reads as a mark when a text has it.
const MARKS: [&str; 5] = ["[PAD]", UNKNOWN, "[CLS]", "[SEP]", "[MASK]"];
/// What is before a piece that does not start a word.
const PREFIX: &str = "##";
/// The most characters of a word that is cut.
const MOST: usize = 100;

/// What a model reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Vocabulary {
    /// 30,522 pieces of English words.
    English,
    /// 105,879 pieces of words in a hundred languages.
    Multilingual,
}

/// What is known of a piece.
#[derive(Debug, Clone, Copy)]
struct Known {
    weight: f32,
    number: u32,
}

type Pieces = HashMap<&'static str, Known>;

/// The pieces, each on a line, and their weights.
type File = (String, Vec<f32>);

static ENGLISH: LazyLock<Pieces> = LazyLock::new(|| {
    static FILE: LazyLock<File> = LazyLock::new(|| file(include_bytes!("bert/uncased.bin")));
    known(&FILE)
});

static MULTILINGUAL: LazyLock<Pieces> = LazyLock::new(|| {
    static FILE: LazyLock<File> = LazyLock::new(|| file(include_bytes!("bert/multilingual.bin")));
    known(&FILE)
});

fn file(bytes: &[u8]) -> File {
    read(bytes).unwrap_or_default()
}

/// The pieces of a file by their text. The number of each is that of its line.
fn known((lines, weights): &'static File) -> Pieces {
    let weights = (0..).zip(weights.iter().copied());
    lines
        .lines()
        .zip(weights.map(|(number, weight)| Known { weight, number }))
        .collect()
}

/// Reads the length of the lines, the lines, and the first byte of each weight, then the second of each, and so on.
fn read(bytes: &[u8]) -> Option<File> {
    let mut raw = Vec::new();
    ZlibDecoder::new(bytes).read_to_end(&mut raw).ok()?;
    let (length, rest) = raw.split_first_chunk::<4>()?;
    let length = usize::try_from(u32::from_le_bytes(*length)).ok()?;
    let (lines, weights) = rest.split_at_checked(length)?;
    let count = weights.len() / 4;
    let weight = |at: usize| {
        let byte = |place: usize| weights[place * count + at];
        f32::from_le_bytes([byte(0), byte(1), byte(2), byte(3)])
    };
    let lines = String::from_utf8(lines.to_vec()).ok()?;
    Some((lines, (0..count).map(weight).collect()))
}

/// A piece of a text.
#[derive(Debug, Clone, PartialEq)]
pub struct Piece {
    /// Its text in the vocabulary.
    pub text: &'static str,
    /// Its bytes in the text.
    pub place: Range<usize>,
    pub weight: f32,
}

impl Vocabulary {
    fn known(self) -> &'static Pieces {
        match self {
            Self::English => &ENGLISH,
            Self::Multilingual => &MULTILINGUAL,
        }
    }

    /// The number that the model knows `piece` by.
    #[must_use]
    pub fn number(self, piece: &str) -> Option<u32> {
        self.known().get(piece).map(|known| known.number)
    }

    /// The pieces of `text`, in order.
    #[must_use]
    pub fn pieces(self, text: &str) -> Vec<Piece> {
        let mut found = Found {
            known: self.known(),
            pieces: Vec::new(),
        };
        let mut from = 0;
        while let Some((at, mark)) = next_mark(&text[from..]) {
            let at = from + at;
            words(&text[from..at], from, &mut found);
            from = at + mark.len();
            found.add(mark, at..from);
        }
        words(&text[from..], from, &mut found);
        found.pieces
    }
}

/// The pieces that were found in a text so far.
struct Found {
    known: &'static Pieces,
    pieces: Vec<Piece>,
}

impl Found {
    fn piece(&self, text: &str, place: Range<usize>) -> Option<Piece> {
        let (text, known) = self.known.get_key_value(text)?;
        Some(Piece {
            text,
            place,
            weight: known.weight,
        })
    }

    fn add(&mut self, text: &str, place: Range<usize>) {
        self.pieces.extend(self.piece(text, place));
    }
}

/// The first mark in `text`, and where it is.
fn next_mark(text: &str) -> Option<(usize, &'static str)> {
    let marks = MARKS.into_iter();
    marks
        .filter_map(|mark| text.find(mark).map(|at| (at, mark)))
        .min()
}

/// Adds the pieces of the words in `text`, which starts at byte `from` of the whole.
fn words(text: &str, from: usize, found: &mut Found) {
    let mut word = Word::default();
    for (at, char) in text.char_indices() {
        let place = from + at..from + at + char.len_utf8();
        let is_space = matches!(char, '\t' | '\n' | '\r');
        if !is_space && (char == '\u{fffd}' || CONTROL.has(char)) {
            continue;
        }
        if char.is_whitespace() {
            word.end(found);
            continue;
        }
        let is_ideograph = is_ideograph(char);
        if is_ideograph {
            word.end(found);
        }
        let plain = char.nfd().filter(|char| !ACCENTS.has(*char));
        for char in plain.flat_map(char::to_lowercase) {
            let is_alone = is_punctuation(char);
            if is_alone {
                word.end(found);
            }
            word.push(char, &place);
            if is_alone {
                word.end(found);
            }
        }
        if is_ideograph {
            word.end(found);
        }
    }
    word.end(found);
}

/// A word that is being read, as the model sees it.
#[derive(Default)]
struct Word {
    text: String,
    /// For each byte of it, the character of the text that it comes from.
    places: Vec<Range<usize>>,
}

impl Word {
    fn push(&mut self, char: char, place: &Range<usize>) {
        self.text.push(char);
        self.places.resize(self.text.len(), place.clone());
    }

    /// Adds its pieces to `found`, and starts another word.
    fn end(&mut self, found: &mut Found) {
        if self.text.is_empty() {
            return;
        }
        let place =
            |part: Range<usize>| self.places[part.start].start..self.places[part.end - 1].end;
        match cut(&self.text, PREFIX, MOST, |piece| found.piece(piece, 0..0)) {
            Some(own) => found
                .pieces
                .extend(own.into_iter().map(|(part, piece)| Piece {
                    place: place(part),
                    ..piece
                })),
            None => found.add(UNKNOWN, place(0..self.text.len())),
        }
        self.text.clear();
        self.places.clear();
    }
}

#[cfg(test)]
mod tests;
