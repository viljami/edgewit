//! What `word_delimiter` and `word_delimiter_graph` cut words at, after Lucene 10.6's `WordDelimiterIterator`: other
//! characters than letters and digits, `aB` and `a1`.

use std::sync::LazyLock;

use fancy_regex::Regex;

use super::words::Words;
use crate::analysis::token::Token;

mod define;
pub mod graph;
pub mod plain;

const LOWER: u8 = 1;
const UPPER: u8 = 2;
const DIGIT: u8 = 4;
const DELIMITER: u8 = 8;
const ALPHA: u8 = LOWER | UPPER;
const ALPHANUM: u8 = ALPHA | DIGIT;

/// What the filter makes of the parts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u16)]
pub enum Rule {
    /// Tokens of the parts that are letters.
    Words = 1,
    /// Tokens of the parts that are numbers.
    Numbers = 2,
    /// Neighbouring parts of letters as one token.
    JoinWords = 4,
    /// Neighbouring parts of numbers as one token.
    JoinNumbers = 8,
    /// All the parts as one token.
    JoinAll = 16,
    /// The word itself.
    Original = 32,
    /// Cuts `aB`.
    Case = 64,
    /// Cuts `a1`.
    Numerics = 128,
    /// Takes `'s` off.
    Possessive = 256,
    /// Leaves the words that a filter marked.
    Marked = 512,
    /// Gives a part its own place in the text, not that of the word (`word_delimiter_graph`).
    Offsets = 1024,
}

/// How words are cut, and what becomes of their parts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parts {
    on: u16,
    /// The kinds of the characters that `type_table` lists.
    kinds: Option<Vec<(char, u8)>>,
    /// Words that stay whole.
    protected: Words,
}

impl Parts {
    fn has(&self, rule: Rule) -> bool {
        self.on & rule as u16 != 0
    }

    /// Whether a part of the kind `kind` is a token.
    fn makes(&self, kind: u8) -> bool {
        self.has(Rule::Words) && kind & ALPHA != 0 || self.has(Rule::Numbers) && kind & DIGIT != 0
    }

    /// Whether a part of the kind `kind` is joined to its like.
    fn joins(&self, kind: u8) -> bool {
        self.has(Rule::JoinWords) && kind & ALPHA != 0
            || self.has(Rule::JoinNumbers) && kind & DIGIT != 0
    }

    fn cut<'w>(&'w self, word: &'w str) -> Cut<'w> {
        let chars: Vec<(usize, char)> = word.char_indices().collect();
        let kinds: Vec<u8> = chars.iter().map(|(_, c)| self.kind(*c)).collect();
        let is_delimiter = |kind: &u8| *kind == DELIMITER;
        let start = kinds.iter().take_while(|kind| is_delimiter(kind)).count();
        let trailing = kinds[start..]
            .iter()
            .rev()
            .take_while(|kind| is_delimiter(kind));
        let stop = kinds.len() - trailing.count();
        let mut cut = Cut {
            word,
            chars,
            kinds,
            bounds: (start, stop),
            possessive: false,
            rules: self,
        };
        cut.possessive = cut.is_possessive(stop);
        cut
    }

    fn kind(&self, c: char) -> u8 {
        match &self.kinds {
            Some(kinds) => kinds
                .iter()
                .rev()
                .find(|(listed, _)| *listed == c)
                .map_or_else(|| kind_of(c), |(_, kind)| *kind),
            // Lucene's table for the first characters tells letters another way.
            None if c < '\u{100}' => match c {
                _ if c.is_lowercase() => LOWER,
                _ if c.is_uppercase() => UPPER,
                '0'..='9' => DIGIT,
                _ => DELIMITER,
            },
            None => kind_of(c),
        }
    }
}

/// The kind of `c` by its Unicode category. A character of two UTF-16 units is one that no word is cut at.
fn kind_of(c: char) -> u8 {
    static CLASSES: LazyLock<Vec<(Regex, u8)>> = LazyLock::new(|| {
        [
            (r"\p{Lu}", UPPER),
            (r"\p{Ll}", LOWER),
            (r"[\p{Lt}\p{Lm}\p{Lo}\p{M}]", ALPHA),
            (r"\p{N}", DIGIT),
        ]
        .into_iter()
        .filter_map(|(class, kind)| Some((Regex::new(class).ok()?, kind)))
        .collect()
    });
    if c.len_utf16() == 2 {
        return ALPHANUM;
    }
    let mut buffer = [0; 4];
    let c = &*c.encode_utf8(&mut buffer);
    CLASSES
        .iter()
        .find(|(class, _)| class.is_match(c).unwrap_or(false))
        .map_or(DELIMITER, |(_, kind)| *kind)
}

/// A part of a word: its characters and its kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Part {
    start: usize,
    end: usize,
    kind: u8,
}

/// A word on its way to its parts.
struct Cut<'w> {
    word: &'w str,
    /// The word's characters, and where they start.
    chars: Vec<(usize, char)>,
    kinds: Vec<u8>,
    /// Without the delimiters at the start and the end.
    bounds: (usize, usize),
    /// Whether it ends in `'s`.
    possessive: bool,
    rules: &'w Parts,
}

impl Cut<'_> {
    fn parts(&self) -> Vec<Part> {
        let (mut at, stop) = self.bounds;
        let mut parts = Vec::new();
        loop {
            while at < stop && self.kinds[at] & DELIMITER != 0 {
                at += 1;
            }
            if at >= stop {
                return parts;
            }
            let start = at;
            at += 1;
            while at < stop && !self.breaks(self.kinds[at - 1], self.kinds[at]) {
                at += 1;
            }
            parts.push(Part {
                start,
                end: at,
                kind: match self.kinds[start] {
                    LOWER | UPPER => ALPHA,
                    kind => kind,
                },
            });
            if at + 1 < stop && self.is_possessive(at + 2) {
                at += 2;
            }
        }
    }

    fn breaks(&self, before: u8, kind: u8) -> bool {
        let (letter, digit) = (|kind| kind & ALPHA != 0, |kind| kind & DIGIT != 0);
        if before & kind != 0
            || (!self.rules.has(Rule::Case) || before & UPPER != 0)
                && letter(before)
                && letter(kind)
        {
            return false;
        }
        self.rules.has(Rule::Numerics)
            || !(letter(before) && digit(kind) || digit(before) && letter(kind))
    }

    /// Whether `'s` is before the character `end`.
    fn is_possessive(&self, end: usize) -> bool {
        self.rules.has(Rule::Possessive)
            && end > 2
            && self.chars[end - 2].1 == '\''
            && matches!(self.chars[end - 1].1, 's' | 'S')
            && self.kinds[end - 3] & ALPHA != 0
            && (end == self.bounds.1 || self.kinds[end] & DELIMITER != 0)
    }

    /// Whether `part` is all there is to the word.
    fn is_single(&self, part: Part) -> bool {
        let (start, stop) = self.bounds;
        part.start == start && part.end == if self.possessive { stop - 2 } else { stop }
    }

    fn is_whole(&self, part: Part) -> bool {
        part.start == 0 && part.end == self.chars.len()
    }

    fn text(&self, part: Part) -> &str {
        &self.word[self.byte(part.start)..self.byte(part.end)]
    }

    fn byte(&self, at: usize) -> usize {
        self.chars
            .get(at)
            .map_or(self.word.len(), |(byte, _)| *byte)
    }

    /// Where `part` would start in `given`, another text of the word, by UTF-16 units.
    fn start_in(&self, part: Part, given: &str) -> Option<usize> {
        let before = &self.chars[..part.start];
        let units: usize = before.iter().map(|(_, c)| c.len_utf16()).sum();
        let mut starts = given
            .char_indices()
            .flat_map(|(at, c)| std::iter::repeat_n(at, c.len_utf16()))
            .chain([given.len()]);
        starts.nth(units)
    }

    fn units(&self) -> usize {
        self.chars.iter().map(|(_, c)| c.len_utf16()).sum()
    }
}

/// Where the characters of a word are in the text it came from, when the word is as long there. Lucene counts UTF-16
/// units, so that a character may have become another one.
struct Places(Vec<usize>);

impl Places {
    fn of(cut: &Cut<'_>, token: &Token, text: &str) -> Option<Self> {
        let given = &text[token.start..token.end];
        if given.encode_utf16().count() != cut.units() {
            return None;
        }
        // The byte that each unit starts at.
        let mut units: Vec<usize> = Vec::with_capacity(cut.units() + 1);
        for (at, c) in given.char_indices() {
            units.extend(std::iter::repeat_n(token.start + at, c.len_utf16()));
        }
        units.push(token.end);
        let mut unit = 0;
        let mut places = Vec::with_capacity(cut.chars.len() + 1);
        for (_, c) in &cut.chars {
            places.push(units[unit]);
            unit += c.len_utf16();
        }
        places.push(token.end);
        Some(Self(places))
    }

    fn at(&self, char: usize) -> usize {
        self.0[char]
    }
}
