//! The tokens of an SQL statement (ADR 0046): names, `` `quoted` `` names, `'strings'` and `"strings"` (OpenSearch's
//! SQL reads double quotes as strings), numbers and symbols. Keywords are names, compared without case. PPL (ADR
//! 0048) reads the same tokens, with its `|`, `==`, `+` and `-`.

use super::parser::Select;
use crate::ppl::parser::Query;

/// One token, with the character position it starts at.
#[derive(Debug, Clone, PartialEq)]
pub enum Token {
    /// A name or keyword, dots included (`o.x`), and `<<x>>`.
    Name(String),
    /// A `` `quoted` `` name: never a keyword.
    Quoted(String),
    Text(String),
    Number(String),
    Symbol(&'static str),
    /// A `SELECT` in parentheses, already read (ADR 0331).
    Select(Box<Select>),
    /// A search of PPL in brackets, already read (ADR 0447).
    Search(Box<Query>),
}

const SYMBOLS: &[&str] = &[
    "<>", "!=", "<=", ">=", "==", "->", "=", "<", ">", "(", ")", ",", "*", ";", "|", "+", "-", "/",
    "%", "[", "]", "^",
];

/// The tokens of `sql`, each with its position. A name holds `%` only in `SHOW` and `DESCRIBE`, whose patterns are
/// names; elsewhere that is an operator.
///
/// # Errors
///
/// The position of a character no token starts with, or of a string or quoted name left open.
pub fn tokens(sql: &str) -> Result<Vec<(Token, usize)>, usize> {
    let chars: Vec<char> = sql.chars().collect();
    let first = sql.split_whitespace().next().unwrap_or_default();
    let patterns = ["SHOW", "DESCRIBE"]
        .iter()
        .any(|word| first.eq_ignore_ascii_case(word));
    let mut out = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        let c = chars[at];
        let start = at;
        if c.is_whitespace() {
            at += 1;
            continue;
        }
        if c == '\'' || c == '"' || c == '`' {
            let (text, end) = quoted(&chars, at, c).ok_or(start)?;
            at = end;
            out.push((
                if c == '`' {
                    Token::Quoted(text)
                } else {
                    Token::Text(text)
                },
                start,
            ));
            continue;
        }
        let signed = c == '-' && chars.get(at + 1).is_some_and(char::is_ascii_digit);
        if c.is_ascii_digit()
            || signed
            || (c == '.' && chars.get(at + 1).is_some_and(char::is_ascii_digit))
        {
            at += 1;
            while at < chars.len() && (chars[at].is_ascii_digit() || chars[at] == '.') {
                at += 1;
            }
            at += exponent(&chars[at..]);
            out.push((Token::Number(chars[start..at].iter().collect()), start));
            continue;
        }
        let part = |at: usize| {
            let is_letter = chars.get(at).is_some_and(|c| {
                c.is_alphanumeric()
                    || matches!(c, '_' | '.' | '-' | '*' | '@')
                    || (patterns && *c == '%')
            });
            usize::from(is_letter) + placeholder(&chars[at..])
        };
        if c.is_alphabetic()
            || matches!(c, '_' | '@' | '.')
            || (patterns && c == '%')
            || placeholder(&chars[at..]) > 0
        {
            while part(at) > 0 {
                at += part(at);
            }
            out.push((Token::Name(chars[start..at].iter().collect()), start));
            continue;
        }
        let rest: String = chars[at..chars.len().min(at + 2)].iter().collect();
        let symbol = SYMBOLS
            .iter()
            .find(|symbol| rest.starts_with(**symbol))
            .ok_or(start)?;
        at += symbol.chars().count();
        out.push((Token::Symbol(symbol), start));
    }
    Ok(joined(out))
}

/// `tokens` with a name and those that a dot ties to it as one, where a part is quoted: `` `o`.`x y` ``.
fn joined(tokens: Vec<(Token, usize)>) -> Vec<(Token, usize)> {
    let mut out: Vec<(Token, usize)> = Vec::new();
    for (token, start) in tokens {
        let tied = match (out.last_mut(), &token) {
            (Some((Token::Quoted(name), _)), Token::Name(next)) if next.starts_with('.') => {
                name.push_str(next);
                true
            }
            (Some((last, _)), Token::Quoted(next)) => match last {
                Token::Name(name) | Token::Quoted(name) if name.ends_with('.') => {
                    *last = Token::Quoted(format!("{name}{next}"));
                    true
                }
                _ => false,
            },
            _ => false,
        };
        if !tied {
            out.push((token, start));
        }
    }
    out
}

/// How long the `<<name>>` is that `chars` start with, or 0 where none does: what PPL's `foreach` puts a name or a value
/// for.
fn placeholder(chars: &[char]) -> usize {
    let Some(rest) = chars.strip_prefix(&['<', '<']) else {
        return 0;
    };
    let is_letter = |c: &&char| c.is_alphanumeric() || **c == '_';
    let name = rest.iter().take_while(is_letter).count();
    let ends = rest.get(name..name + 2) == Some(&['>', '>']);
    if name > 0 && ends { name + 4 } else { 0 }
}

/// How long the exponent is that `chars` start with: `e3`, `E-3`, or 0 where none does.
fn exponent(chars: &[char]) -> usize {
    let digits = |from: usize| {
        chars
            .iter()
            .skip(from)
            .take_while(|c| c.is_ascii_digit())
            .count()
    };
    let signed = usize::from(matches!(chars.get(1), Some('+' | '-')));
    match chars.first() {
        Some('e' | 'E') if digits(1 + signed) > 0 => 1 + signed + digits(1 + signed),
        _ => 0,
    }
}

/// The text of a quoted token starting at `at`, a doubled quote standing for one, and the position after it.
fn quoted(chars: &[char], at: usize, quote: char) -> Option<(String, usize)> {
    let mut text = String::new();
    let mut i = at + 1;
    while i < chars.len() {
        if chars[i] == quote {
            if chars.get(i + 1) == Some(&quote) {
                text.push(quote);
                i += 2;
                continue;
            }
            return Some((text, i + 1));
        }
        if chars[i] == '\\' && quote != '`' && i + 1 < chars.len() {
            // Only a quote and a `\` are escaped; `\d` stays as it is for a pattern, and `\%` for `LIKE`.
            if !matches!(chars[i + 1], '\'' | '"' | '\\') {
                text.push('\\');
            }
            text.push(chars[i + 1]);
            i += 2;
            continue;
        }
        text.push(chars[i]);
        i += 1;
    }
    None
}

#[cfg(test)]
mod tests;

/// The most operators and open parentheses a SQL or PPL statement may hold. OpenSearch refuses expressions nested
/// deeper than 1000; Edgewit counts every operator, so that no expression it parses can nest deeper, and its
/// recursive parsers and the trees they build cannot overflow the stack.
pub const MAX_NESTING: usize = 1000;

/// OpenSearch's reason for an expression nested too deep.
pub const TOO_DEEP: &str = "Expression nesting depth exceeds the maximum allowed [1000]; simplify the query or reduce \
                            the number of chained conditions.";

/// Whether `tokens` hold more than [`MAX_NESTING`] operators and open parentheses.
#[must_use]
pub fn too_deep(tokens: &[(Token, usize)]) -> bool {
    tokens
        .iter()
        .filter(|(token, _)| match token {
            Token::Symbol(symbol) => !matches!(*symbol, "," | ";" | "|" | ")" | "[" | "]" | "^"),
            Token::Name(name) => ["AND", "OR", "NOT", "XOR"]
                .iter()
                .any(|word| name.eq_ignore_ascii_case(word)),
            _ => false,
        })
        .nth(MAX_NESTING)
        .is_some()
}
