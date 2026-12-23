//! Jörg Caumanns' stemmer for German, which the filter `german_stem` still has, after Lucene 10.6: under the Apache licence 2.0,
//! copyright The Apache Software Foundation.

use super::rules::is_letter;

/// Letters that stand for one sound, with the sign that one is written as while endings are cut.
const SOUNDS: [(&[char], char); 6] = [
    (&['s', 'c', 'h'], '$'),
    (&['c', 'h'], '§'),
    (&['e', 'i'], '%'),
    (&['i', 'e'], '&'),
    (&['i', 'g'], '#'),
    (&['s', 't'], '!'),
];
/// Stands for the letter before it.
const AGAIN: char = '*';

pub fn stem(word: &str) -> String {
    let word = word.to_lowercase();
    // Java looks at UTF-16 units, where a letter beyond the first plane is two that are none.
    if !word.chars().all(|c| is_letter(c) && c.len_utf16() == 1) {
        return word;
    }
    let (mut signs, hidden) = signs(&word);
    cut(&mut signs, hidden);
    if signs.len() > 5 && signs.ends_with(&['e', 'r', 'i', 'n', AGAIN]) {
        signs.pop();
        cut(&mut signs, hidden);
    }
    if let Some(last) = signs.last_mut().filter(|last| **last == 'z') {
        *last = 'x';
    }
    let mut letters = letters(&signs);
    if letters.len() > 4 {
        let mut places = letters.windows(4);
        if let Some(place) = places.position(|part| part == ['g', 'e', 'g', 'e']) {
            letters.drain(place..place + 2);
        }
    }
    letters.into_iter().collect()
}

/// `word` with a sign for each of [`SOUNDS`] and [`AGAIN`] for the second of two equal letters; and how many letters fewer
/// that makes.
fn signs(word: &str) -> (Vec<char>, usize) {
    let mut word: Vec<char> = word.chars().collect();
    let mut hidden = 0;
    let mut at = 0;
    while at < word.len() {
        if at > 0 && word[at] == word[at - 1] {
            word[at] = AGAIN;
        }
        match word[at] {
            'ä' => word[at] = 'a',
            'ö' => word[at] = 'o',
            'ü' => word[at] = 'u',
            'ß' => {
                word[at] = 's';
                word.insert(at + 1, 's');
                hidden += 1;
            }
            _ => {}
        }
        if let Some((sound, sign)) = SOUNDS
            .iter()
            .find(|(sound, _)| word[at..].starts_with(sound))
        {
            word[at] = *sign;
            word.drain(at + 1..at + sound.len());
            hidden += sound.len() - 1;
        }
        at += 1;
    }
    (word, hidden)
}

/// Takes endings off while more than three signs are left.
fn cut(signs: &mut Vec<char>, hidden: usize) {
    while signs.len() > 3 {
        let letters = signs.len() + hidden;
        let ending = match signs[..] {
            [.., 'n', 'd'] if letters > 5 => 2,
            [.., 'e', 'm' | 'r'] if letters > 4 => 2,
            [.., 'e' | 's' | 'n' | 't'] => 1,
            _ => return,
        };
        signs.truncate(signs.len() - ending);
    }
}

/// The letters that `signs` stand for.
fn letters(signs: &[char]) -> Vec<char> {
    let mut letters: Vec<char> = Vec::with_capacity(signs.len());
    for sign in signs {
        match SOUNDS.iter().find(|(_, other)| other == sign) {
            Some((sound, _)) => letters.extend(*sound),
            None if *sign == AGAIN => letters.extend(letters.last().copied()),
            None => letters.push(*sign),
        }
    }
    letters
}
