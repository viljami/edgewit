//! `gsub`: replaces each match of a Java regular expression in a string, or in each string of a list, with Java's
//! replacement syntax (`$1`, `${name}`, `\$` for a dollar sign).
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/gsub/>

use fancy_regex::{Captures, Regex};

use super::{Step, case::Strings};
use crate::{error::IndexError, ingest::config::Config};

/// Compiles the option `name` as a Java regular expression.
///
/// # Errors
///
/// OpenSearch's `parse_exception` `[name] Invalid regex pattern. <why>`.
pub fn regex(config: &mut Config, name: &str) -> Result<Regex, IndexError> {
    let pattern = config.string(name)?;
    Regex::new(&pattern).map_err(|error| {
        config.error(
            Some(name),
            format!("[{name}] Invalid regex pattern. {error}"),
        )
    })
}

/// Parses `gsub`: `field`, `pattern`, `replacement`, `target_field`, `ignore_missing`.
///
/// # Errors
///
/// OpenSearch's `parse_exception` for missing options or a pattern that does not compile.
pub fn gsub(config: &mut Config) -> Result<Box<dyn Step>, IndexError> {
    let pattern = regex(config, "pattern")?;
    let replacement = config.string("replacement")?;
    let change = move |text: &str| replace_all(&pattern, text, &replacement);
    Ok(Box::new(Strings::parse(config, Box::new(change))?))
}

/// `text` with each match of `pattern` replaced as Java's `Matcher.replaceAll` replaces it.
fn replace_all(pattern: &Regex, text: &str, replacement: &str) -> Result<String, IndexError> {
    let mut out = String::new();
    let mut last = 0;
    for captures in pattern.captures_iter(text) {
        let captures = captures.map_err(|error| IndexError::illegal_argument(error.to_string()))?;
        let Some(whole) = captures.get(0) else {
            continue;
        };
        out.push_str(&text[last..whole.start()]);
        expand(&captures, replacement, &mut out)?;
        last = whole.end();
    }
    out.push_str(&text[last..]);
    Ok(out)
}

/// Writes Java's `replacement` for `captures`.
fn expand(
    captures: &Captures<'_, str>,
    replacement: &str,
    out: &mut String,
) -> Result<(), IndexError> {
    let mut chars = replacement.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => {
                let escaped = chars.next().ok_or_else(|| {
                    IndexError::illegal_argument("character to be escaped is missing")
                })?;
                out.push(escaped);
            }
            '$' => {
                let group = if chars.peek() == Some(&'{') {
                    chars.next();
                    let name: String = chars.by_ref().take_while(|ch| *ch != '}').collect();
                    captures
                        .name(&name)
                        .ok_or_else(|| {
                            IndexError::illegal_argument(format!("No group with name {{{name}}}"))
                        })?
                        .as_str()
                        .to_owned()
                } else {
                    let first = chars
                        .next()
                        .and_then(|ch| ch.to_digit(10))
                        .ok_or_else(|| IndexError::illegal_argument("Illegal group reference"))?;
                    let mut number = first as usize;
                    // Java takes more digits while they still name a group.
                    while let Some(next) = chars.peek().and_then(|ch| ch.to_digit(10)) {
                        let longer = number * 10 + next as usize;
                        if longer >= captures.len() {
                            break;
                        }
                        number = longer;
                        chars.next();
                    }
                    if number >= captures.len() {
                        return Err(IndexError::illegal_argument(format!("No group {number}")));
                    }
                    captures
                        .get(number)
                        .map_or_else(String::new, |found| found.as_str().to_owned())
                };
                out.push_str(&group);
            }
            ch => out.push(ch),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
