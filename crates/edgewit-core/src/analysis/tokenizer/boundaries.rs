//! `standard` and `uax_url_email`, after Lucene 10.6's `StandardTokenizer` and `UAX29URLEmailTokenizer`: words between the
//! boundaries of Unicode (UAX #29), and for the second also whole URLs and mail addresses.

use super::{
    ALPHANUM, NUM, Span,
    scanner::Scanner,
    tables::{STANDARD, START, Tables},
};

const SOUTHEAST_ASIAN: &str = "<SOUTHEAST_ASIAN>";
pub const IDEOGRAPHIC: &str = "<IDEOGRAPHIC>";
pub const HIRAGANA: &str = "<HIRAGANA>";
pub const KATAKANA: &str = "<KATAKANA>";
pub const HANGUL: &str = "<HANGUL>";
const EMOJI: &str = "<EMOJI>";
const URL: &str = "<URL>";
const EMAIL: &str = "<EMAIL>";

/// The state to start in where a URL would be a wrong one: its host goes on after its top-level domain.
const NO_URL: u16 = 1;
/// How many characters `mailto` has.
const MAILTO: usize = 6;

/// The words that `standard` finds in `text`, of at most `max` characters: as [`spans`], which takes several times as
/// long for plain words of ASCII.
pub fn standard(text: &str, max: usize) -> Vec<Span> {
    if max < 2 {
        // No word is found behind a character that takes two units of UTF-16.
        return self::spans(&STANDARD, text, max);
    }
    let mut spans = Vec::new();
    let mut start = 0;
    while start < text.len() {
        let end = part_end(text.as_bytes(), start);
        let part = &text[start..end];
        let known = spans.len();
        if !plain(part, start, max, &mut spans) {
            spans.truncate(known);
            let found = self::spans(&STANDARD, part, max).into_iter();
            spans.extend(found.map(|(from, to, kind)| (start + from, start + to, kind)));
        }
        start = end;
    }
    spans
}

/// Where the part of `text` that starts at `start` ends: before a space that ASCII follows. No word goes on there, nor
/// does anything change the space.
fn part_end(text: &[u8], start: usize) -> usize {
    let pairs = text[start..].windows(2).skip(1);
    let found = pairs.zip(start + 1..).find_map(|(pair, at)| {
        let ends = pair[0] == b' ' && pair[1].is_ascii();
        ends.then_some(at)
    });
    found.unwrap_or(text.len())
}

/// Adds the words of `part`, which is at `offset` in its text, unless they need more than the rules for ASCII.
fn plain(part: &str, offset: usize, max: usize, spans: &mut Vec<Span>) -> bool {
    let bytes = part.as_bytes();
    let mut at = 0;
    while let Some(byte) = bytes.get(at) {
        if !byte.is_ascii() || *byte == b'_' {
            return false;
        }
        let start = at;
        while goes_on(bytes, at) {
            at += 1;
        }
        if at == start {
            at += 1;
            continue;
        }
        if at - start > max {
            return false;
        }
        let has_letter = bytes[start..at].iter().any(u8::is_ascii_alphabetic);
        let kind = if has_letter { ALPHANUM } else { NUM };
        spans.push((offset + start, offset + at, kind));
    }
    true
}

/// Whether a word that has reached `at` goes on with the byte there.
fn goes_on(bytes: &[u8], at: usize) -> bool {
    let is = |at: Option<usize>, kind: fn(&u8) -> bool| {
        at.and_then(|at| bytes.get(at)).is_some_and(kind)
    };
    let between = |kind| is(at.checked_sub(1), kind) && is(Some(at + 1), kind);
    let letters = || between(u8::is_ascii_alphabetic);
    let digits = || between(u8::is_ascii_digit);
    match bytes.get(at) {
        Some(b'_') => is(at.checked_sub(1), |byte| {
            byte.is_ascii_alphanumeric() || *byte == b'_'
        }),
        Some(b'.' | b'\'') => letters() || digits(),
        Some(b':') => letters(),
        Some(b',' | b';') => digits(),
        byte => byte.is_some_and(u8::is_ascii_alphanumeric),
    }
}

/// The words that `tables` find in `text`, of at most `max` characters.
pub fn spans(tables: &'static Tables, text: &str, max: usize) -> Vec<Span> {
    let mut scanner = Scanner::new(tables, text);
    let mut spans = Vec::new();
    let (mut at, mut state) = (0, START);
    while let Some((end, action)) = scanner.longest(state, at, max) {
        let from = at;
        at = match action {
            // The character after it only shows where it ends.
            12 => scanner.before(end),
            14 => {
                state = NO_URL;
                continue;
            }
            15 => scanner.after(from, MAILTO),
            _ => end,
        };
        let kind = match action {
            2 => NUM,
            3 | 15 => ALPHANUM,
            4 => EMOJI,
            5 => SOUTHEAST_ASIAN,
            6 => HANGUL,
            7 => IDEOGRAPHIC,
            8 => KATAKANA,
            9 => HIRAGANA,
            10 => EMAIL,
            11..=13 => URL,
            _ => continue,
        };
        if action != 11 {
            state = START;
        }
        spans.push((scanner.byte(from), scanner.byte(at), kind));
    }
    spans
}
