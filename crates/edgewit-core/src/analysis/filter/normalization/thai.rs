//! Lucene 10.6's `ThaiNormalizer`: one spelling for the marks and vowels of a word.

pub const SARA_AA: char = '\u{E32}';
pub const SARA_AM: char = '\u{E33}';
pub const SARA_E: char = '\u{E40}';
pub const SARA_AE: char = '\u{E41}';
pub const LAKKHANGYAO: char = '\u{E45}';
pub const NIKHAHIT: char = '\u{E4D}';

/// How often to put the marks of a word in order. A word needs one or two rounds; only a text made of marks needs more.
const ROUNDS: usize = 100;

pub fn normalize(word: &str) -> String {
    let mut word = composed(word);
    for _ in 0..ROUNDS {
        if !reorder(&mut word) {
            break;
        }
    }
    let mut once = String::with_capacity(word.len() * 3);
    let mut last = None;
    for c in word {
        match last {
            Some(last) if last == c && repeats_for_nothing(c) => continue,
            // Of two tone marks the last one counts.
            Some(last) if is_tone(last) && is_tone(c) => {
                once.pop();
            }
            _ => {}
        }
        once.push(c);
        last = Some(c);
    }
    once
}

/// `word` without the marks that have no letter, and with one character for a vowel written as two.
fn composed(word: &str) -> Vec<char> {
    let chars: Vec<char> = word
        .chars()
        .filter(|c| !matches!(c, '\u{200B}' | '\u{200C}'))
        .skip_while(|c| is_vowel_mark(*c) || matches!(c, '\u{E48}'..='\u{E4E}'))
        .collect();
    let mut composed = Vec::with_capacity(chars.len());
    let mut rest = chars.as_slice();
    while let [first, after @ ..] = rest {
        rest = after;
        match rest {
            [SARA_E, after @ ..] if *first == SARA_E => {
                composed.push(SARA_AE);
                rest = after;
            }
            [SARA_AA, after @ ..] if *first == NIKHAHIT => {
                composed.push(SARA_AM);
                rest = after;
            }
            [tone, SARA_AA, after @ ..] if *first == NIKHAHIT && is_tone(*tone) => {
                composed.extend([*tone, SARA_AM]);
                rest = after;
            }
            _ => {
                let kept = composed.last().copied().is_some_and(keeps_lakkhangyao);
                composed.push(if *first == LAKKHANGYAO && !kept {
                    SARA_AA
                } else {
                    *first
                });
            }
        }
    }
    composed
}

/// Puts a tone mark after a vowel mark, and before a vowel that follows the letter; whether there was one to move.
fn reorder(word: &mut [char]) -> bool {
    let mut changed = false;
    for at in 1..word.len() {
        let (first, second) = (word[at - 1], word[at]);
        if is_silent_or_tone(first) && is_vowel_mark(second)
            || is_follow_vowel(first) && is_tone(second)
        {
            word.swap(at - 1, at);
            changed = true;
        }
    }
    changed
}

fn is_tone(c: char) -> bool {
    matches!(c, '\u{E48}'..='\u{E4B}')
}

/// A tone mark, or thanthakhat, which silences a letter.
pub fn is_silent_or_tone(c: char) -> bool {
    is_tone(c) || c == '\u{E4C}'
}

/// A vowel above or below its letter.
pub fn is_vowel_mark(c: char) -> bool {
    matches!(c, '\u{E31}' | '\u{E34}'..='\u{E3A}' | '\u{E47}')
}

fn is_follow_vowel(c: char) -> bool {
    matches!(c, '\u{E30}' | SARA_AA | SARA_AM | LAKKHANGYAO)
}

fn repeats_for_nothing(c: char) -> bool {
    matches!(c, '\u{E30}'..='\u{E3A}' | LAKKHANGYAO | '\u{E47}'..='\u{E4E}')
}

/// The letters ฤ and ฦ, which `ๅ` makes long. Elsewhere it is a mistake for `า`.
pub fn keeps_lakkhangyao(before: char) -> bool {
    matches!(before, '\u{E24}' | '\u{E26}')
}

#[cfg(test)]
mod tests;
