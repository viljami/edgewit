//! `suggest`: other spellings of a text, from the words of a field. Each shard gives its own, beside its hits, and the
//! coordinating node puts them together. ADR 0164.
//! <https://docs.opensearch.org/3.10/search-plugins/searching-data/did-you-mean/>

mod completion;
mod distance;
mod options;
mod phrase;
mod reduce;
mod spelling;
mod term;
pub mod words;

use std::time::Duration;

use serde::{Deserialize, Serialize};
use tantivy::Searcher;

pub use completion::Completed;
pub use reduce::reduce;

use self::{
    completion::Completion, options::Shape, phrase::Phrase, spelling::Spelling, words::Reading,
};
use super::{
    Target,
    compile::Context,
    request::{SearchRequest, unknown_key},
};
use crate::{
    error::IndexError,
    json_tree::{Field, Kind, Node},
    shard::Shard,
};

/// The body's `suggest`.
#[derive(Debug, Clone, PartialEq)]
pub struct Suggest {
    /// In the order of their names.
    pub suggestions: Vec<Suggestion>,
    /// Whether the search has nothing else to find: no query and no aggregations. It has no hits then.
    pub alone: bool,
}

/// One text to find other spellings of.
#[derive(Debug, Clone, PartialEq)]
pub struct Suggestion {
    pub name: String,
    text: Option<String>,
    shape: Shape,
    suggester: Suggester,
}

#[derive(Debug, Clone, PartialEq)]
enum Suggester {
    /// For each word, the words near it.
    Term(Spelling),
    /// For the whole text, the likely ones near it.
    Phrase(Box<Phrase>),
    /// The texts that start with the text, and their documents.
    Completion(Box<Completion>),
}

impl Suggestion {
    /// The type name as the request spells it.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self.suggester {
            Suggester::Term(_) => "term",
            Suggester::Phrase(_) => "phrase",
            Suggester::Completion(_) => "completion",
        }
    }
}

/// The suggestions for a part of a text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub text: String,
    /// Where the part starts and how long it is, in UTF-16 units.
    pub offset: usize,
    pub length: usize,
    /// What the score of a choice must be above.
    pub cutoff: f64,
    pub choices: Vec<Choice>,
}

/// One suggested text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Choice {
    pub text: String,
    pub score: f32,
    /// In how many documents the word is. For a phrase, with `prune`: 1 when `collate` finds a document with it, else 0.
    pub freq: Option<u64>,
    /// The text with its changed words in tags.
    pub highlighted: Option<String>,
}

/// Parses the body's `suggest`.
///
/// # Errors
///
/// OpenSearch's `parsing_exception`, `parse_exception`, `illegal_argument_exception`,
/// `named_object_not_found_exception` and `x_content_parse_exception`.
pub fn parse(field: &Field) -> Result<Suggest, IndexError> {
    let Some(fields) = field.value.fields() else {
        return Err(unknown_key(field));
    };
    let mut text = None;
    let mut suggestions: Vec<Suggestion> = Vec::new();
    for field in fields {
        let name = field.name.as_str();
        match &field.value.kind {
            Kind::Object(params) => suggestions.push(suggestion(name, params)?),
            Kind::Null | Kind::Array(_) => {
                let reason = format!("unexpected token [{}] after [{name}]", field.value.token());
                return Err(IndexError::parsing(reason, field.value.pos));
            }
            _ if name == "text" => text = Some(options::text(&field.value)),
            _ => {
                let reason = format!("[suggest] does not support [{name}]");
                return Err(IndexError::illegal_argument(reason));
            }
        }
    }
    for suggestion in &mut suggestions {
        suggestion.text = suggestion.text.take().or_else(|| text.clone());
    }
    suggestions.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(Suggest {
        suggestions,
        alone: false,
    })
}

fn suggestion(name: &str, params: &[Field]) -> Result<Suggestion, IndexError> {
    let (mut text, mut prefix, mut regex) = (None, None, None);
    let mut found = None;
    for field in params {
        let values = match &field.value.kind {
            Kind::Object(_) => {
                found = Some(suggester(field)?);
                continue;
            }
            Kind::Null => continue,
            // As in OpenSearch, a list is its last value.
            Kind::Array(items) => items
                .iter()
                .filter(|item| item.fields().is_none())
                .collect(),
            _ => vec![&field.value],
        };
        for value in values {
            let of = match field.name.as_str() {
                "text" => &mut text,
                "prefix" => &mut prefix,
                "regex" => &mut regex,
                other => {
                    let reason = format!("suggestion does not support [{other}]");
                    return Err(IndexError::parsing(reason, value.pos));
                }
            };
            *of = Some(options::text(value));
        }
    }
    let (shape, mut suggester) =
        found.ok_or_else(|| IndexError::parse("missing suggestion object"))?;
    if let Suggester::Completion(completion) = &mut suggester {
        completion.prefix.clone_from(&prefix);
        completion.regex = regex.clone().filter(|_| text.is_none());
    }
    Ok(Suggestion {
        name: name.to_owned(),
        text: text.or(prefix).or(regex),
        shape,
        suggester,
    })
}

fn suggester(field: &Field) -> Result<(Shape, Suggester), IndexError> {
    let node: &Node = &field.value;
    let params = node.fields().unwrap_or_default();
    match field.name.as_str() {
        "term" => {
            let (shape, spelling) = term::parse(params)?;
            Ok((shape, Suggester::Term(spelling)))
        }
        "phrase" => {
            let (shape, phrase) = phrase::parse(params)?;
            Ok((shape, Suggester::Phrase(Box::new(phrase))))
        }
        "completion" => {
            let (shape, completion) = completion::parse(params)?;
            Ok((shape, Suggester::Completion(Box::new(completion))))
        }
        other => Err(crate::suggest::not_found(other, node.pos)),
    }
}

/// What a shard gives for each suggestion: entries, and the texts of completions unless there are none.
pub type Suggested = (Vec<Vec<Entry>>, Vec<Vec<Completed>>);

/// Runs `search`, the query of `request` on `shard`, and counts it, unless the request only suggests, which
/// [`on_shard`] counts.
///
/// # Errors
///
/// Those of `search`.
pub(super) fn counted<T>(
    request: &SearchRequest,
    shard: &Shard,
    search: impl FnOnce() -> Result<T, IndexError>,
) -> Result<(T, Duration), IndexError> {
    if request.suggest.as_ref().is_some_and(|of| of.alone) {
        return Ok((search()?, Duration::ZERO));
    }
    shard.counters.query(&request.stats, search)
}

/// What the shard `target` of `targets` suggests for each suggestion of `request`: one entry for each part of its text, and
/// for a completion the texts it finds.
///
/// # Errors
///
/// OpenSearch's `search_phase_execution_exception` for a field that is not mapped, an analyzer the index does not
/// have, a suggestion without a text, and what each suggester refuses.
pub fn on_shard(
    suggest: &Suggest,
    (targets, target): (&[Target], usize),
    request: &SearchRequest,
) -> Result<Suggested, IndexError> {
    let (meta, shard) = &targets[target];
    let _running = suggest.alone.then(|| shard.counters.suggests.begin());
    let searcher: Searcher = shard.searcher();
    let ctx = Context::of((meta, shard), &searcher, 0);
    let entries = suggest
        .suggestions
        .iter()
        .map(|suggestion| suggestion.entries(&ctx))
        .collect::<Result<_, _>>()
        .map_err(|err| err.on_shard(&meta.name))?;
    let mut each = suggest.suggestions.iter();
    let completed = if each.any(|of| matches!(of.suggester, Suggester::Completion(_))) {
        completion::on_shard(&suggest.suggestions, (targets, target), request)?
    } else {
        Vec::new()
    };
    Ok((entries, completed))
}

impl Suggestion {
    fn entries(&self, ctx: &Context<'_>) -> Result<Vec<Entry>, IndexError> {
        let shape = &self.shape;
        // A masked field splits the text as it does for others, and has no words.
        let shown = &Context {
            mappings: ctx.mappings.shown(),
            ..*ctx
        };
        let reading = Reading::of(shown, &shape.field, shape.analyzer.as_deref())?;
        let shard_size = shape.per_shard()?;
        let text = || {
            self.text
                .as_deref()
                .ok_or_else(|| IndexError::illegal_argument("The required text option is missing"))
        };
        match &self.suggester {
            Suggester::Term(spelling) => {
                term::entries(ctx, &shape.field, &reading, (text()?, shard_size), spelling)
            }
            Suggester::Phrase(phrase) => {
                let mut ready = phrase.on(ctx, &shape.field, &reading)?;
                ready.entry(text()?, shard_size).map(|entry| vec![entry])
            }
            Suggester::Completion(_) => Ok(Vec::new()),
        }
    }
}

/// The length of `text` in UTF-16 units, as Java counts it.
fn units(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

#[cfg(test)]
mod tests;
