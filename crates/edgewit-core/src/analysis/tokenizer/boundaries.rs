//! `standard` and `uax_url_email`, after Lucene 10.6's `StandardTokenizer` and `UAX29URLEmailTokenizer`: words between the
//! boundaries of Unicode (UAX #29), and for the second also whole URLs and mail addresses.

use super::{
    ALPHANUM, NUM, Span,
    scanner::Scanner,
    tables::{START, Tables},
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
