//! `word_delimiter_graph`, after Lucene 10.6's `WordDelimiterGraphFilter`: a joined token starts where its first part does
//! and spans them all, so that a phrase finds the word either way.

use super::{Cut, Part, Parts, Places, Rule};
use crate::analysis::token::{Step, Token, Tokens};

/// A token between two positions of the word, from the characters `start` to `end`.
struct Piece {
    /// What it reads when it is not all between them.
    joined: Option<String>,
    from: u32,
    to: u32,
    start: usize,
    end: usize,
}

/// Parts to be joined.
#[derive(Default)]
struct Joined {
    text: String,
    from: u32,
    start: usize,
    end: usize,
    kind: u8,
    count: usize,
}

impl Joined {
    fn add(&mut self, cut: &Cut<'_>, part: Part, position: u32) {
        if self.count == 0 {
            self.kind = part.kind;
            self.start = part.start;
            self.from = position;
        }
        self.text.push_str(cut.text(part));
        self.end = part.end;
        self.count += 1;
    }

    /// As a piece up to `position`, which moves on if no part is a token since its start.
    fn piece(self, position: u32) -> Piece {
        Piece {
            joined: Some(self.text),
            from: self.from,
            to: position,
            start: self.start,
            end: self.end,
        }
    }
}

/// The pieces of the word `cut`, in Lucene's order.
fn pieces(rules: &Parts, cut: &Cut<'_>, parts: &[Part]) -> Vec<Piece> {
    let part_of = |part: &Part, position: u32| Piece {
        joined: None,
        from: position,
        to: position + 1,
        start: part.start,
        end: part.end,
    };
    let mut pieces = Vec::new();
    let mut position = 0;
    if let Some(part) = parts.first().filter(|part| cut.is_single(**part)) {
        pieces.push(part_of(part, position));
        position += 1;
    } else {
        let mut like = Joined::default();
        let mut all = Joined::default();
        let mut last = 0;
        let mut flush = |like: &mut Joined, position: &mut u32, pieces: &mut Vec<Piece>| {
            let like = std::mem::take(like);
            if like.count == 0 {
                return;
            }
            if *position == like.from {
                *position += 1;
            }
            last = like.count;
            if like.count != 1 || !rules.makes(like.kind) {
                pieces.push(like.piece(*position));
            }
        };
        for part in parts {
            if like.count > 0 && like.kind & part.kind == 0 {
                flush(&mut like, &mut position, &mut pieces);
            }
            if rules.joins(part.kind) {
                like.add(cut, *part, position);
            }
            if rules.has(Rule::JoinAll) {
                all.add(cut, *part, position);
            }
            if rules.makes(part.kind) {
                pieces.push(part_of(part, position));
                position += 1;
            }
        }
        flush(&mut like, &mut position, &mut pieces);
        if all.count > last {
            if position == all.from {
                position += 1;
            }
            pieces.push(all.piece(position));
        }
    }
    pieces.sort_by_key(|piece| (piece.start, std::cmp::Reverse(piece.end)));
    if rules.has(Rule::Original) {
        let whole = Piece {
            joined: None,
            from: 0,
            to: position.max(1),
            start: 0,
            end: cut.chars.len(),
        };
        pieces.insert(0, whole);
    }
    pieces
}

pub fn apply(tokens: &mut Tokens<'_>, rules: &Parts) {
    let (steps, after) = tokens.take();
    let mut found: Vec<Step> = Vec::with_capacity(steps.len());
    let mut pending = 0;
    // No part starts before the one ahead of it.
    let mut last_start = 0;
    for (step, token) in steps {
        if tokens.budget.is_spent() {
            break;
        }
        if rules.has(Rule::Marked) && token.keyword {
            found.push((step, token));
            continue;
        }
        pending += step;
        let cut = rules.cut(&token.text);
        let parts = cut.parts();
        if parts.first().is_some_and(|part| cut.is_whole(*part))
            || rules.protected.contains(&token.text)
        {
            found.push((std::mem::take(&mut pending), token));
            continue;
        }
        if parts.is_empty() {
            if rules.has(Rule::Original) {
                pending = 0;
                found.push((step, token));
            }
            continue;
        }
        let places = if rules.has(Rule::Offsets) {
            Places::of(&cut, &token, tokens.text)
        } else {
            None
        };
        let mut position = 0;
        for piece in pieces(rules, &cut, &parts) {
            let (start, end) = match &places {
                Some(places) => (places.at(piece.start), places.at(piece.end)),
                None => (token.start, token.end),
            };
            let start = start.max(last_start);
            let end = end.max(last_start);
            last_start = start;
            let text = piece
                .joined
                .unwrap_or_else(|| cut.word[cut.byte(piece.start)..cut.byte(piece.end)].to_owned());
            tokens.budget.spend(text.len());
            let step = std::mem::take(&mut pending) + piece.from - position;
            position = piece.from;
            found.push((
                step,
                Token {
                    text,
                    start,
                    end,
                    length: piece.to - piece.from,
                    ..token.clone()
                },
            ));
        }
    }
    tokens.put(found, after);
}
