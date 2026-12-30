//! Filters that look at more than one token: `unique`, `limit` and `fingerprint`.

use std::collections::{BTreeSet, HashSet};

use crate::analysis::token::{Reads, Token, Tokens};

const FINGERPRINT: &str = "fingerprint";

/// OpenSearch's `unique`: a word that the text had before goes, and the words after it move up. With `same_position`,
/// only a word that is twice at one position goes.
pub fn unique(tokens: &mut Tokens<'_>, same_position: bool) {
    let mut seen: HashSet<String> = HashSet::new();
    let mut gone = 0;
    let mut before = None;
    let mut list = Vec::with_capacity(tokens.list.len());
    for mut token in std::mem::take(&mut tokens.list) {
        let step = before.map_or(token.position + 1, |before| token.position - before);
        before = Some(token.position);
        if same_position && step > 0 {
            seen.clear();
        }
        if seen.insert(token.text.clone()) {
            token.position -= gone;
            list.push(token);
        } else {
            gone += step;
        }
    }
    tokens.end -= gone;
    tokens.list = list;
}

/// Lucene's `LimitTokenCountFilter`. Unless it reads `all`, the text ends as far as the tokenizer has read for the last
/// token that it lets through.
pub fn limit(tokens: &mut Tokens<'_>, max: usize, all: bool) {
    let Some(last) = max.checked_sub(1).and_then(|last| tokens.list.get(last)) else {
        return;
    };
    let all = all || tokens.reads == Reads::End;
    let after = tokens
        .list
        .last()
        .map_or(0, |token| tokens.end - token.position);
    // Lucene counts the tokens that a filter took out before the last one again at the end.
    let gap = match max.checked_sub(2).map(|before| &tokens.list[before]) {
        Some(before) => (last.position - before.position).saturating_sub(1),
        None => last.position,
    };
    tokens.end = last.position + if all { after } else { gap + 1 };
    if !all {
        // It read no more tokens than those.
        tokens.refused = None;
        tokens.cut = true;
        tokens.end_offset = match tokens.reads {
            Reads::Token => last.end,
            Reads::Delimiter => {
                let next = tokens.text[last.end..].chars().next();
                last.end + next.map_or(0, char::len_utf8)
            }
            Reads::All | Reads::End => tokens.end_offset,
        };
    }
    tokens.list.truncate(max);
}

/// Lucene's `FingerprintFilter`: one token of all the words, sorted and each once; none when it is over `max` long.
pub fn fingerprint(tokens: &mut Tokens<'_>, separator: char, max: usize) {
    let words: BTreeSet<Vec<u16>> = tokens
        .list
        .drain(..)
        .map(|token| token.text.encode_utf16().collect())
        .collect();
    let mut text = String::new();
    for word in &words {
        if !text.is_empty() {
            text.push(separator);
        }
        text.push_str(&String::from_utf16_lossy(word));
    }
    tokens.end = 1;
    if words.is_empty() || text.encode_utf16().count() > max {
        return;
    }
    tokens.end = 2;
    tokens.reads = Reads::End;
    tokens.list.push(Token {
        text,
        position: 0,
        start: 0,
        end: tokens.end_offset,
        kind: FINGERPRINT,
        ..Token::default()
    });
}
