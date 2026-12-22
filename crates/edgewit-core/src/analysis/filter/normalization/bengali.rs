//! Bengali letters that sound alike, after Lucene 10.6: under the Apache licence 2.0, copyright The Apache Software Foundation.

const VIRAMA: char = '\u{09CD}';

pub fn normalize(word: &str) -> String {
    let mut word: Vec<char> = word.chars().collect();
    let mut at = 0;
    while at < word.len() {
        match word[at] {
            '\u{0981}' => {
                word.remove(at);
                continue;
            }
            '\u{09C0}' => word[at] = '\u{09BF}',
            '\u{09C2}' => word[at] = '\u{09C1}',
            '\u{0995}' if word[at + 1..].starts_with(&[VIRAMA, '\u{09BF}']) => {
                if at == 0 {
                    word.splice(..3, ['\u{0996}']);
                } else {
                    word.splice(at + 1..at + 3, ['\u{0996}']);
                }
            }
            '\u{0999}' => word[at] = '\u{0982}',
            '\u{09AF}' if at > 0 && word[at - 1] == VIRAMA => {
                at = ya_after_virama(&mut word, at);
                continue;
            }
            '\u{09AC}' if at > 0 && word[at - 1] == VIRAMA => {
                at = ba_after_virama(&mut word, at);
                continue;
            }
            '\u{0983}' => match word.get(at + 1) {
                Some(next) => word[at] = *next,
                None if word.len() <= 3 => word[at] = '\u{09B9}',
                None => {
                    word.pop();
                }
            },
            '\u{09B6}' | '\u{09B7}' => word[at] = '\u{09B8}',
            '\u{09A3}' => word[at] = '\u{09A8}',
            '\u{09DC}' | '\u{09DD}' => word[at] = '\u{09B0}',
            '\u{09CE}' => word[at] = '\u{09A4}',
            _ => {}
        }
        at += 1;
    }
    word.into_iter().collect()
}

/// Ja phala, `্য`: a vowel sign after the first consonant, and silent later on. Where to go on from.
fn ya_after_virama(word: &mut Vec<char>, at: usize) -> usize {
    if at == 2 {
        word[1] = '\u{09C7}';
        if word.get(3) == Some(&'\u{09BE}') {
            word.remove(3);
        }
        word.remove(2);
        2
    } else {
        word.drain(at - 1..=at);
        at - 1
    }
}

/// Ba phala, `্ব`: silent after the first consonant and in a cluster of three, else it doubles the consonant before it.
fn ba_after_virama(word: &mut Vec<char>, at: usize) -> usize {
    if at == 2 || at >= 5 && word[at - 3] == VIRAMA {
        word.drain(at - 1..=at);
        at - 1
    } else {
        if at > 2 {
            word[at - 1] = word[at - 2];
            word.remove(at);
            return at;
        }
        at + 1
    }
}
