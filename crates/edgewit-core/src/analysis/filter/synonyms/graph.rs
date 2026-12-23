//! `synonym_graph`, after Lucene 10.6's `SynonymGraphFilter`: each phrase that a rule adds is a path of its own beside the
//! text's words, and the tokens say how many positions they span.

use super::{Entry, SYNONYM, Synonyms};
use crate::analysis::token::{Step, Token, Tokens};

/// A token between two places of the graph.
struct Edge {
    token: Token,
    from: u32,
    to: u32,
}

pub fn apply(synonyms: &Synonyms, tokens: &mut Tokens<'_>) {
    let (steps, after) = tokens.take();
    let mut found: Vec<Step> = Vec::with_capacity(steps.len());
    // The place that the last token starts at, one more than Lucene's, and the one that the next starts at.
    let (mut last, mut next) = (0, 1);
    let mut at = 0;
    while at < steps.len() && !tokens.budget.is_spent() {
        let Some((entry, count)) = synonyms.find(&steps[at..]) else {
            let (step, token) = steps[at].clone();
            last += step;
            next = last + token.length;
            found.push((step, token));
            at += 1;
            continue;
        };
        for edge in edges(entry, &steps[at..at + count], &mut next) {
            tokens.budget.spend(edge.token.text.len());
            let token = Token {
                length: edge.to - edge.from,
                ..edge.token
            };
            found.push((edge.from - last, token));
            last = edge.from;
        }
        at += count;
    }
    tokens.put(found, after);
}

/// The paths of `entry`'s phrases, and of the text's own `words` if they stay, from the place `next` to one that they
/// share, which is the next one then: first the first word of each, then the rest of one after another.
fn edges(entry: &Entry, words: &[Step], next: &mut u32) -> Vec<Edge> {
    let (first, last) = (&words[0].1, &words[words.len() - 1].1);
    let mut paths: Vec<Vec<Token>> = entry
        .phrases
        .iter()
        .map(|phrase| {
            phrase
                .iter()
                .map(|word| Token {
                    text: word.clone(),
                    position: 0,
                    start: first.start,
                    end: last.end,
                    kind: SYNONYM,
                    length: 1,
                    keyword: false,
                })
                .collect()
        })
        .collect();
    if entry.keeps {
        paths.push(words.iter().map(|(_, token)| token.clone()).collect());
    }
    let inner = |path: &Vec<Token>| u32::try_from(path.len() - 1).unwrap_or(u32::MAX);
    let start = *next;
    let end = start + paths.iter().map(inner).sum::<u32>() + 1;
    *next = end;
    let mut firsts = Vec::with_capacity(paths.len());
    let mut others = Vec::new();
    let mut place = start;
    for path in paths {
        let count = path.len();
        for (at, token) in path.into_iter().enumerate() {
            let from = if at == 0 { start } else { place };
            let to = if at + 1 == count {
                end
            } else {
                place += 1;
                place
            };
            let edges = if at == 0 { &mut firsts } else { &mut others };
            edges.push(Edge { token, from, to });
        }
    }
    firsts.append(&mut others);
    firsts
}
