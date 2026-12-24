//! `classic`, after Lucene 10.6's `ClassicTokenizer`: words, companies, acronyms, hosts and mail addresses.

use super::{
    ALPHANUM, MAX_TOKEN_LENGTH, NUM,
    scanner::Scanner,
    tables::{CLASSIC, START},
};
use crate::analysis::{params::Params, refusal::Refusal, token::Token};

const HOST: &str = "<HOST>";

/// `max_token_length`.
///
/// # Errors
///
/// OpenSearch's error for a length that is no number or less than 1.
pub fn length(params: &Params) -> Result<usize, Refusal> {
    let Some(max) = params.int("max_token_length")? else {
        return Ok(MAX_TOKEN_LENGTH);
    };
    let max = usize::try_from(max).ok().filter(|max| *max > 0);
    max.ok_or_else(|| Refusal::on_use("maxTokenLength must be greater than zero"))
}

/// The tokens of `text`. One of more than `max` characters is left out, and its position stays empty.
pub fn tokens(text: &str, max: usize) -> Vec<Token> {
    let mut scanner = Scanner::new(&CLASSIC, text);
    let mut tokens = Vec::new();
    let (mut at, mut position) = (0, 0);
    while let Some((end, action)) = scanner.longest(START, at, usize::MAX) {
        let (from, units) = (at, end - at);
        at = end;
        let kind = match action {
            2 => ALPHANUM,
            3 => "<CJ>",
            4 => NUM,
            5 | 8 => HOST,
            6 => "<COMPANY>",
            7 => "<APOSTROPHE>",
            9 => "<ACRONYM>",
            10 => "<EMAIL>",
            _ => continue,
        };
        if units <= max {
            let (start, end) = (scanner.byte(from), scanner.byte(end));
            // A host with a dot at its end is written without it, but its offsets have it.
            let written = if action == 8 { end - 1 } else { end };
            tokens.push(Token {
                text: text[start..written].to_owned(),
                position,
                start,
                end,
                kind,
                length: 1,
                keyword: false,
            });
        }
        position += 1;
    }
    tokens
}
