//! Lucene 10.6's `ThaiRepeatFilter`: `ๆ` says a word again, so it becomes that word.

use crate::analysis::token::{Step, Token, Tokens};

const MAIYAMOK: char = 'ๆ';

pub fn repeated(tokens: &mut Tokens<'_>) {
    let text = tokens.text;
    let (steps, after) = tokens.take();
    let mut found: Vec<Step> = Vec::with_capacity(steps.len());
    let mut last = String::new();
    'tokens: for (step, token) in steps {
        let word = token.text.trim_end_matches(MAIYAMOK);
        let times = (token.text.len() - word.len()) / MAIYAMOK.len_utf8();
        if times == 0 {
            last.clone_from(&token.text);
            found.push((step, token));
            continue;
        }
        let mut step = step;
        let mut start = token.start;
        if !word.is_empty() {
            word.clone_into(&mut last);
            let signs = text[token.start..token.end].char_indices().rev();
            start += signs.take(times).last().map_or(0, |(at, _)| at);
            found.push((
                step,
                Token {
                    text: last.clone(),
                    end: start,
                    ..token.clone()
                },
            ));
            step = 1;
        } else if last.is_empty() {
            continue;
        }
        for sign in 1..=times {
            if !tokens.budget.spend(last.len()) {
                break 'tokens;
            }
            let next = text[start..token.end].chars().next();
            let end = if sign == times {
                token.end
            } else {
                start + next.map_or(0, char::len_utf8)
            };
            found.push((
                step,
                Token {
                    text: last.clone(),
                    start,
                    end,
                    ..token.clone()
                },
            ));
            step = 1;
            start = end;
        }
    }
    tokens.put(found, after);
}

#[cfg(test)]
mod tests;
