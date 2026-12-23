//! `html_strip`: removes HTML from a string field ([`crate::html`]). A text without both `<` and `>` is left as it is, as
//! OpenSearch does.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/html-strip/>

use super::{Step, case::Strings};
use crate::{error::IndexError, html, ingest::config::Config};

/// Parses `html_strip`: `field`, `target_field`, `ignore_missing`.
///
/// # Errors
///
/// OpenSearch's `parse_exception` for missing options.
pub fn parse(config: &mut Config) -> Result<Box<dyn Step>, IndexError> {
    Ok(Box::new(Strings::parse(
        config,
        Box::new(|text: &str| Ok(strip(text))),
    )?))
}

/// `text` without its HTML.
#[must_use]
pub fn strip(text: &str) -> String {
    if !text.contains('<') || !text.contains('>') {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for edit in html::edits(text, &[]) {
        out.push_str(&text[last..edit.start]);
        out.push_str(&edit.with);
        last = edit.end;
    }
    out.push_str(&text[last..]);
    out
}

#[cfg(test)]
mod tests;
