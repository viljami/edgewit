//! The `SELECT`s in parentheses of a statement (ADR 0331), read before the statement around them, from the inside out:
//! each becomes one token between its parentheses.

use super::{Parser, SqlError, Token};

/// How deep `SELECT`s may stand in each other.
const DEEPEST: usize = 16;

/// `tokens` of the statement `text`, which stands in `depth` others, with each `SELECT` in parentheses as one.
///
/// # Errors
///
/// Those of a `SELECT` in parentheses, and more of them in each other than [`DEEPEST`].
pub(super) fn nested(
    text: &str,
    tokens: &[(Token, usize)],
    depth: usize,
) -> Result<Vec<(Token, usize)>, SqlError> {
    let mut out = Vec::with_capacity(tokens.len());
    let mut at = 0;
    while let Some(token) = tokens.get(at) {
        out.push(token.clone());
        at += 1;
        let is_open = matches!(token.0, Token::Symbol("("));
        let Some((Token::Name(word), start)) = tokens.get(at).filter(|_| is_open) else {
            continue;
        };
        if !word.eq_ignore_ascii_case("SELECT") {
            continue;
        }
        if depth >= DEEPEST {
            return Err(SqlError::illegal_argument(format!(
                "SELECTs may stand at most {DEEPEST} deep in each other"
            )));
        }
        let end = closing(tokens, at);
        let inner = nested(text, &tokens[at + 1..end], depth + 1)?;
        let mut parser = Parser {
            text,
            end: tokens
                .get(end)
                .map_or_else(|| text.chars().count(), |(_, close)| *close),
            tokens: inner,
            at: 0,
        };
        let select = parser
            .select()
            .and_then(|select| match parser.tokens.get(parser.at) {
                None => Ok(select),
                Some(_) => Err(parser.unexpected()),
            });
        // The end of a `SELECT` in parentheses is its `)`.
        let select = select.map_err(|error| match tokens.get(end) {
            Some((_, close)) if error == SqlError::eof() => SqlError::parser(")", close + 1),
            _ => error,
        })?;
        out.push((Token::Select(Box::new(select)), *start));
        at = end;
    }
    Ok(out)
}

/// The place of the `)` that closes the parentheses which `at` is in, or the number of tokens.
fn closing(tokens: &[(Token, usize)], at: usize) -> usize {
    let mut depth = 1_usize;
    let found = tokens[at..].iter().position(|(token, _)| {
        match token {
            Token::Symbol("(") => depth += 1,
            Token::Symbol(")") => depth -= 1,
            _ => {}
        }
        depth == 0
    });
    found.map_or(tokens.len(), |found| found + at)
}

#[cfg(test)]
mod tests;
