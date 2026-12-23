//! `thai`, after Lucene 10.6's `ThaiTokenizer`: Thai has no spaces between words, so they come from a dictionary. Lucene
//! uses the one of Java, whose licence keeps it out of Edgewit; [`words`] has another.

use std::sync::LazyLock;

use super::{Span, WORD};
use crate::java_regex::JavaRegex;

mod words;

/// Thai letters and vowels, but not the digits, `฿`, `๏`, `๚` and `๛`.
const THAI: &str = r"\u{E01}-\u{E3A}\u{E40}-\u{E4E}";

/// Where Java's word boundaries leave more than one character together. The first group is Thai, the second a word of
/// other letters or digits. A match without either starts with something else, such as `$` in `$5`, and is no token.
static RUNS: LazyLock<Option<JavaRegex>> = LazyLock::new(|| {
    // What goes with the character before it.
    let mark = format!(r"[[\p{{M}}\p{{Cf}}\p{{No}}\p{{Nl}}]--[{THAI}\u{{200B}}]]*");
    let letter = format!(r"[\p{{L}}--[{THAI}\p{{Han}}\p{{Hiragana}}\p{{Katakana}}]]{mark}");
    let letters = format!(r#"{letter}(?:['".‧\p{{Pd}}]?{letter})*"#);
    let digit = format!(r"\p{{Nd}}{mark}");
    let digits = format!(r#"{digit}(?:[.,'"٫]?{digit})*"#);
    let from_digits = format!(r"(?:{digits}{letters})*(?:{digits}[%&‰¢]?)?");
    let other = format!(
        r"(?:\p{{Han}}{mark})+|(?:\p{{Hiragana}}{mark})+|(?:\p{{Katakana}}{mark})+|(?:{letters})?{from_digits}"
    );
    JavaRegex::native(&format!(
        r"([[{THAI}]--\p{{M}}][{THAI}]*)|[\p{{Sc}}#.]{from_digits}|[\p{{No}}\p{{Nl}}]{mark}(?:{letters})?{from_digits}|({other})"
    ))
    .ok()
});

/// The words of `text`.
pub fn spans(text: &str) -> Vec<Span> {
    let mut spans = Vec::new();
    for run in RUNS.iter().flat_map(|runs| runs.captures(text)) {
        if let Some(thai) = run.get(1) {
            let words = words::split(thai.as_str()).into_iter();
            spans
                .extend(words.map(|(start, end)| (thai.start() + start, thai.start() + end, WORD)));
        } else if let Some(other) = run.get(2).filter(|other| !other.as_str().is_empty()) {
            spans.push((other.start(), other.end(), WORD));
        }
    }
    spans
}
