//! `synonym`, after Lucene 10.6's `SynonymFilter`: the words that a rule adds go to the positions of the text's own words,
//! one after another, so that a phrase of more words than the text had runs into the words after it.

use super::{SYNONYM, Synonyms};
use crate::analysis::token::{Step, Token, Tokens};

/// A word that a rule adds at a position.
struct Added {
    text: String,
    /// Where it ends, when that is not where the word at its position ends.
    end: Option<usize>,
    length: u32,
}

pub fn apply(synonyms: &Synonyms, tokens: &mut Tokens<'_>) {
    let (steps, after) = tokens.take();
    let Some((_, last)) = steps.last() else {
        return tokens.put(steps, after);
    };
    let after_text = (last.start, last.end);
    let mut added: Vec<Vec<Added>> = Vec::new();
    // Whether the rules leave each word where it is.
    let mut stays = vec![true; steps.len()];
    let mut at = 0;
    while at < steps.len() && !tokens.budget.is_spent() {
        let Some((entry, count)) = synonyms.find(&steps[at..]) else {
            at += 1;
            continue;
        };
        let end = steps[at + count - 1].1.end;
        for phrase in &entry.phrases {
            let places = at + phrase.len();
            if added.len() < places {
                added.resize_with(places, Vec::new);
            }
            for (place, word) in phrase.iter().enumerate() {
                tokens.budget.spend(word.len());
                let single = phrase.len() == 1;
                added[at + place].push(Added {
                    text: word.clone(),
                    end: single.then_some(end),
                    length: if single && entry.keeps {
                        u32::try_from(count).unwrap_or(u32::MAX)
                    } else {
                        1
                    },
                });
            }
        }
        stays[at..at + count].fill(entry.keeps);
        at += count;
    }
    let mut found: Vec<Step> = Vec::new();
    let mut added = added.into_iter();
    for (stays, (step, token)) in stays.into_iter().zip(steps) {
        let (start, end) = (token.start, token.end);
        let words = added.next().unwrap_or_default();
        if stays {
            found.push((step, token));
        }
        push(&mut found, words, u32::from(!stays), (start, end));
    }
    // What is left goes after the text, at the place of its last word.
    for words in added {
        push(&mut found, words, 1, after_text);
    }
    tokens.put(found, after);
}

/// Puts `words` at one position, `step` after the one before.
fn push(found: &mut Vec<Step>, words: Vec<Added>, mut step: u32, (start, end): (usize, usize)) {
    for word in words {
        let token = Token {
            text: word.text,
            position: 0,
            start,
            end: word.end.unwrap_or(end),
            kind: SYNONYM,
            length: word.length,
            ..Token::default()
        };
        found.push((std::mem::take(&mut step), token));
    }
}
