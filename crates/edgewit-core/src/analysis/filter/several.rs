//! Filters that put more tokens at the position of a word, or take them away, after Lucene 10.6: `keyword_repeat`,
//! `remove_duplicates`, `pattern_capture`, `common_grams`, and `asciifolding` with `preserve_original`.

use std::collections::HashSet;

use super::{letters, words::Words};
use crate::{
    analysis::token::{Step, Token, Tokens},
    java_regex::JavaRegex,
};

const GRAM: &str = "gram";

/// Lucene's `KeywordRepeatFilter`: each token twice, and no stemmer changes the first.
pub fn twice(tokens: &mut Tokens<'_>) {
    let (steps, after) = tokens.take();
    let mut found = Vec::with_capacity(steps.len() * 2);
    for (step, token) in steps {
        if !tokens.budget.spend(token.text.len()) {
            break;
        }
        let as_is = Token {
            keyword: true,
            ..token.clone()
        };
        found.push((step, as_is));
        found.push((
            0,
            Token {
                keyword: false,
                ..token
            },
        ));
    }
    tokens.put(found, after);
}

/// Lucene's `RemoveDuplicatesTokenFilter`: a word once at each position.
pub fn once(tokens: &mut Tokens<'_>) {
    let mut seen: HashSet<String> = HashSet::new();
    let mut at = None;
    tokens.retain(|token| {
        if at.replace(token.position) != Some(token.position) {
            seen.clear();
        }
        seen.insert(token.text.clone())
    });
}

/// `asciifolding` with `preserve_original`: a token that it changes, and the token as it was.
pub fn folded(tokens: &mut Tokens<'_>) {
    let (steps, after) = tokens.take();
    let mut found = Vec::with_capacity(steps.len());
    for (step, token) in steps {
        let text = letters::ascii(&token.text);
        if text == token.text {
            found.push((step, token));
            continue;
        }
        if !tokens.budget.spend(text.len()) {
            break;
        }
        found.push((
            step,
            Token {
                text,
                ..token.clone()
            },
        ));
        found.push((0, token));
    }
    tokens.put(found, after);
}

/// Lucene's `PatternCaptureGroupTokenFilter`: what the groups of `patterns` hold in each token, from left to right, after
/// the token itself with `original`.
pub fn captures(tokens: &mut Tokens<'_>, patterns: &[JavaRegex], original: bool) {
    let (steps, after) = tokens.take();
    let mut found: Vec<Step> = Vec::with_capacity(steps.len());
    'tokens: for (mut step, token) in steps {
        let mut parts: Vec<_> = patterns
            .iter()
            .map(|pattern| groups(pattern, &token.text, original).peekable())
            .collect();
        let before = found.len();
        if original {
            found.push((std::mem::take(&mut step), token.clone()));
        }
        // The first pattern goes first where two start at the same place.
        while let Some((_, which)) = parts
            .iter_mut()
            .enumerate()
            .filter_map(|(which, parts)| Some((parts.peek()?.0, which)))
            .min()
        {
            let Some((start, end)) = parts[which].next() else {
                break;
            };
            if !tokens.budget.spend(end - start) {
                break 'tokens;
            }
            let part = Token {
                text: token.text[start..end].to_owned(),
                ..token.clone()
            };
            found.push((std::mem::take(&mut step), part));
        }
        drop(parts);
        if found.len() == before {
            found.push((step, token));
        }
    }
    tokens.put(found, after);
}

/// Where the groups of `pattern` are in `text`: those that hold anything, and not all of it with `original`.
fn groups<'t>(
    pattern: &'t JavaRegex,
    text: &'t str,
    original: bool,
) -> impl Iterator<Item = (usize, usize)> + 't {
    pattern
        .captures(text)
        .flat_map(|captures| {
            let groups: Vec<_> = (1..captures.len())
                .filter_map(|group| captures.get(group))
                .map(|found| (found.start(), found.end()))
                .collect();
            groups
        })
        .filter(move |(start, end)| {
            start != end && !(original && *start == 0 && *end == text.len())
        })
}

/// Lucene's `CommonGramsFilter`: a common word together with each of its neighbours, as one more token.
pub fn common(tokens: &mut Tokens<'_>, words: &Words) {
    let (steps, after) = tokens.take();
    let mut found: Vec<Step> = Vec::with_capacity(steps.len());
    let mut before: Option<(Token, bool)> = None;
    for (step, token) in steps {
        let is_common = words.contains(&token.text);
        if let Some((before, _)) = before.filter(|(_, was_common)| *was_common || is_common) {
            let text = format!("{}_{}", before.text, token.text);
            if !tokens.budget.spend(text.len()) {
                break;
            }
            let gram = Token {
                text,
                position: 0,
                start: before.start,
                end: token.end,
                kind: GRAM,
                length: 2,
                ..Token::default()
            };
            found.push((0, gram));
        }
        found.push((step, token.clone()));
        before = Some((token, is_common));
    }
    tokens.put(found, after);
}

/// Lucene's `CommonGramsQueryFilter`, after [`common`]: without the words that a pair of words stands for.
pub fn common_for_query(tokens: &mut Tokens<'_>) {
    let (steps, after) = tokens.take();
    let mut found: Vec<Step> = Vec::with_capacity(steps.len());
    let mut steps = steps.into_iter().peekable();
    while let Some((step, token)) = steps.next() {
        let is_gram = token.kind == GRAM;
        match steps.peek() {
            Some((_, next)) if next.kind == GRAM => {}
            // The last word is in the pair before it.
            None if found.last().is_some_and(|(_, last)| last.kind == GRAM) => {}
            _ if is_gram => found.push((1, Token { length: 1, ..token })),
            _ => found.push((step, token)),
        }
    }
    tokens.put(found, after);
}
