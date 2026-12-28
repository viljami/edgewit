//! `gsub`: replaces each match of a Java regular expression in a string, or in each string of a list, with Java's
//! replacement syntax (`$1`, `${name}`, `\$` for a dollar sign).
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/gsub/>

use fancy_regex::Regex;

use super::{Step, case::Strings};
use crate::{error::IndexError, ingest::config::Config, java_regex::Replacement};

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

/// How large a value a `gsub` may grow to. A short pattern with a long replacement over many matches would
/// otherwise build an unbounded string and exhaust memory; the Mustache renderer caps its output the same way.
const MAX_OUTPUT_BYTES: usize = 64 << 20;

/// `text` with each match of `pattern` replaced as Java's `Matcher.replaceAll` replaces it.
fn replace_all(pattern: &Regex, text: &str, replacement: &str) -> Result<String, IndexError> {
    let mut out = String::new();
    let mut last = 0;
    // Java reads the replacement at the first match, so a wrong one is no error before that.
    let mut with = None;
    for captures in pattern.captures_iter(text) {
        let captures = captures.map_err(|error| IndexError::illegal_argument(error.to_string()))?;
        let Some(whole) = captures.get(0) else {
            continue;
        };
        out.push_str(&text[last..whole.start()]);
        if with.is_none() {
            with = Some(Replacement::new(replacement, pattern)?);
        }
        if let Some(with) = &with {
            with.write(&captures, &mut out);
        }
        if out.len() > MAX_OUTPUT_BYTES {
            return Err(IndexError::illegal_argument(format!(
                "the gsub replacement grows the value past the maximum of {MAX_OUTPUT_BYTES} bytes"
            )));
        }
        last = whole.end();
    }
    out.push_str(&text[last..]);
    Ok(out)
}

#[cfg(test)]
mod tests;
