//! Lucene's char filters as OpenSearch names them, which change the text before the tokenizer reads it: `html_strip`,
//! `mapping` and `pattern_replace`.
//! <https://docs.opensearch.org/3.10/analyzers/character-filters/index/>

use std::collections::BTreeMap;

use super::{
    budget::{Budget, PLACED},
    offsets::{Edit, Filtered},
    params::Params,
};
use crate::{
    error::IndexError,
    html,
    java_regex::{JavaRegex, Replacement},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CharFilter {
    /// Takes HTML out, but for these elements.
    Html(Vec<String>),
    /// Replaces the longest text that has a mapping.
    Mapping(BTreeMap<String, String>),
    Pattern(JavaRegex, Replacement),
    /// One spelling for Thai marks and vowels, before the `thai` analyzer looks for words. No setting names it.
    Thai,
}

impl CharFilter {
    /// The char filter OpenSearch has without a definition.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        (name == "html_strip").then(|| Self::Html(Vec::new()))
    }

    /// Whether `name` is a char filter that OpenSearch has only with settings of its own.
    #[must_use]
    pub fn needs_settings(name: &str) -> bool {
        ["mapping", "pattern_replace"].contains(&name)
    }

    /// The char filter that `params` define as `name`, of the type `kind`; `None` for a type that does not exist.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for settings it refuses.
    pub fn define(name: &str, kind: &str, params: &Params) -> Result<Option<Self>, IndexError> {
        Ok(Some(match kind {
            "html_strip" => Self::Html(params.list("escaped_tags").unwrap_or_default()),
            "mapping" => Self::Mapping(mappings(params)?),
            "pattern_replace" => {
                let pattern = params
                    .string("pattern")
                    .filter(|pattern| !pattern.is_empty());
                let pattern = pattern.ok_or_else(|| {
                    IndexError::illegal_argument(format!(
                        "pattern is missing for [{name}] char filter of type 'pattern_replace'"
                    ))
                })?;
                let pattern =
                    JavaRegex::new(&pattern, &params.string("flags").unwrap_or_default())?;
                let with =
                    pattern.replacement(&params.string("replacement").unwrap_or_default())?;
                Self::Pattern(pattern, with)
            }
            _ => return Ok(None),
        }))
    }

    /// Whether OpenSearch also applies the filter to a pattern, such as `query_string`'s `Wor*`, and in a normalizer.
    #[must_use]
    pub fn normalizes(&self) -> bool {
        !matches!(self, Self::Html(_))
    }

    /// Whether the filter spends a [`Budget`].
    #[must_use]
    pub fn spends(&self) -> bool {
        !matches!(self, Self::Html(_) | Self::Thai)
    }

    /// The most bytes that the filter makes of a text of `bytes`.
    #[must_use]
    pub fn longest(&self, bytes: usize) -> usize {
        match self {
            Self::Html(_) | Self::Thai => bytes,
            Self::Mapping(mappings) => {
                let longest = mappings.values().map(String::len).max().unwrap_or(0);
                bytes.saturating_mul(longest.max(1))
            }
            Self::Pattern(pattern, with) => with.longest(pattern, bytes),
        }
    }

    pub fn apply(&self, filtered: &mut Filtered<'_>) {
        let edits = match self {
            Self::Html(kept) => html::edits(&filtered.text, kept),
            Self::Mapping(mappings) => mapped(&filtered.text, mappings, &mut filtered.budget),
            Self::Thai => thai::edits(&filtered.text),
            Self::Pattern(pattern, with) => {
                pattern.edits(&filtered.text, with, &mut filtered.budget)
            }
        };
        filtered.edit(&edits);
    }
}

fn mappings(params: &Params) -> Result<BTreeMap<String, String>, IndexError> {
    params.refuse(&["mappings_path"])?;
    let rules = params.lines("mappings").ok_or_else(|| {
        IndexError::illegal_argument(
            "mapping requires either `mappings` or `mappings_path` to be configured",
        )
    })?;
    let mut mappings = BTreeMap::new();
    for (line, rule) in rules {
        let Some((from, to)) = rule.rsplit_once("=>") else {
            return Err(IndexError::illegal_argument(format!(
                "Line [{line}]: Invalid mapping rule : [{rule}]"
            )));
        };
        let (from, to) = (unescape(from.trim())?, unescape(to.trim())?);
        if mappings.insert(from.clone(), to).is_some() {
            return Err(IndexError::illegal_argument(format!(
                "match \"{from}\" was already added"
            )));
        }
    }
    Ok(mappings)
}

/// A side of a mapping rule with `\n`, `\t`, `\u0041` and their like written out.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for a `\` with nothing after it.
pub fn unescape(text: &str) -> Result<String, IndexError> {
    let invalid = || IndexError::illegal_argument(format!("Invalid escaped char in [{text}]"));
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        out.push(match chars.next().ok_or_else(invalid)? {
            'n' => '\n',
            't' => '\t',
            'r' => '\r',
            'b' => '\u{8}',
            'f' => '\u{C}',
            'u' => {
                let code: String = chars.by_ref().take(4).collect();
                u32::from_str_radix(&code, 16)
                    .ok()
                    .filter(|_| code.len() == 4)
                    .and_then(char::from_u32)
                    .ok_or_else(invalid)?
            }
            other => other,
        });
    }
    Ok(out)
}

/// The replacements of `mappings` in `text`: at each place the longest one.
fn mapped(text: &str, mappings: &BTreeMap<String, String>, budget: &mut Budget) -> Vec<Edit> {
    let longest = mappings.keys().map(String::len).max().unwrap_or(0);
    let mut edits = Vec::new();
    let mut at = 0;
    while let Some(c) = text[at..].chars().next() {
        let found = (1..=longest.min(text.len() - at)).rev().find_map(|len| {
            let from = text.get(at..at + len)?;
            mappings.get(from).map(|with| (len, with))
        });
        let Some((len, with)) = found else {
            at += c.len_utf8();
            continue;
        };
        if !budget.spend(with.len().saturating_mul(PLACED)) {
            break;
        }
        edits.push(Edit {
            start: at,
            end: at + len,
            with: with.clone(),
        });
        at += len;
    }
    edits
}

mod thai;

#[cfg(test)]
mod tests;
