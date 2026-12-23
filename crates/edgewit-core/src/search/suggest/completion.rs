//! The `completion` suggester: the texts of a `completion` field that start as a search does, those of the highest weight
//! first, each with its document. ADR 0166.
//! <https://docs.opensearch.org/3.10/search-plugins/searching-data/autocomplete/#completion-suggester>

mod best;
mod near;
mod parse;
mod scan;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tantivy::{DocAddress, Searcher};

pub use parse::parse;

use self::{best::Best, near::Near, scan::Finds};
use super::{Suggester, Suggestion, options::Shape, units};
use crate::{
    completion::forms,
    error::IndexError,
    fields,
    mapping::{CompletionField, FieldType},
    search::{
        Target, annotate, collect::Hit, compile::Context, highlight::Markers, lucene_regex::Regex,
        render_hit::render_hit, request::SearchRequest, rescore::io,
    },
};

/// What a completion suggestion looks for.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Completion {
    /// What the texts start with, unless it is the suggestion's text.
    pub prefix: Option<String>,
    /// What they start with as a regular expression, when there is no prefix or text.
    pub regex: Option<String>,
    fuzzy: Option<Fuzzy>,
    /// The syntax of the regular expression.
    flags: Option<u32>,
    skip_duplicates: bool,
    /// Whether it has `contexts`, which only a field with contexts takes.
    contexts: bool,
}

/// How many edits a text may be from the prefix.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Fuzzy {
    edits: usize,
    transpositions: bool,
    /// The shortest prefix that may have edits.
    min_length: usize,
    /// How much of the prefix has none.
    prefix_length: usize,
    /// Whether lengths and edits are in characters, not in bytes.
    unicode_aware: bool,
}

impl Default for Fuzzy {
    fn default() -> Self {
        Self {
            edits: 1,
            transpositions: true,
            min_length: 3,
            prefix_length: 1,
            unicode_aware: false,
        }
    }
}

/// A completed text, and its document as the answer shows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Completed {
    pub text: String,
    pub score: f32,
    shown: String,
}

/// A text found on a shard.
#[derive(Debug, Clone, PartialEq)]
struct Found {
    score: f32,
    text: String,
    address: DocAddress,
    /// The number of its document on the shard.
    global: u64,
}

/// What a shard completes for each of `suggestions`: nothing for other suggesters.
///
/// # Errors
///
/// OpenSearch's `search_phase_execution_exception` for a field of another type, a suggestion without a text, and a
/// regular expression that does not parse.
pub fn on_shard(
    suggestions: &[Suggestion],
    (targets, target): (&[Target], usize),
    request: &SearchRequest,
) -> Result<Vec<Vec<Completed>>, IndexError> {
    let (meta, shard) = &targets[target];
    let searcher: Searcher = shard.searcher();
    let ctx = Context::of((meta, shard), &searcher, 0);
    let options = suggestions.iter().map(|suggestion| {
        let Suggester::Completion(completion) = &suggestion.suggester else {
            return Ok(Vec::new());
        };
        let found = completion
            .find(&ctx, &suggestion.shape, suggestion.text.as_deref())
            .map_err(|err| err.on_shard(&meta.name))?;
        show(found, (targets, target), request)
    });
    options.collect()
}

impl Completion {
    fn find(
        &self,
        ctx: &Context<'_>,
        shape: &Shape,
        text: Option<&str>,
    ) -> Result<Vec<Found>, IndexError> {
        let refused = |reason: String| Err(IndexError::illegal_argument(reason));
        // Its analyzer must be one of the index, but the field's own reads the text.
        super::words::Reading::of(ctx, &shape.field, shape.analyzer.as_deref())?;
        let path = &shape.field;
        let Some(FieldType::Completion(field)) = fields::lookup(ctx.mappings, path) else {
            return refused(format!("Field [{path}] is not a completion suggest field"));
        };
        if self.contexts {
            return refused(format!("suggester [{path}] doesn't expect any context"));
        }
        let keep = shape.size().min(shape.per_shard()?);
        let finds = self.finds(field, text)?;
        let scan = scan::Scan::of(ctx, ctx.mappings.target(path), &finds);
        let mut best = Best::new(keep, self.skip_duplicates);
        loop {
            scan.run(&mut best).map_err(io)?;
            match best.done() {
                Ok(found) => return Ok(found),
                Err(wider) => best = wider,
            }
        }
    }

    fn finds(&self, field: &CompletionField, text: Option<&str>) -> Result<Finds, IndexError> {
        let prefix = self.prefix.as_deref();
        if let (None, Some(regex)) = (prefix, &self.regex) {
            if self.fuzzy.is_some() {
                let reason = "can not use 'fuzzy' options with 'regex";
                return Err(IndexError::illegal_argument(reason));
            }
            if regex.is_empty() {
                return Ok(Finds::Starts(Vec::new()));
            }
            let flags = self.flags.unwrap_or(crate::search::lucene_regex::ALL);
            let regex = Regex::new(regex, flags, false).map_err(IndexError::illegal_argument)?;
            return Ok(Finds::Regex(regex));
        }
        let text = prefix
            .or(text)
            .ok_or_else(|| IndexError::illegal_argument("The required text option is missing"))?;
        let starts = forms(&field.search_analyzer(), field.reads(), text);
        Ok(match &self.fuzzy {
            Some(fuzzy) if !starts.is_empty() => Finds::Near(Near::new(&starts, fuzzy)),
            _ => Finds::Starts(starts),
        })
    }
}

/// `found` with their documents, as hits of `request` show them.
fn show(
    found: Vec<Found>,
    (targets, target): (&[Target], usize),
    request: &SearchRequest,
) -> Result<Vec<Completed>, IndexError> {
    let hits: Vec<Hit> = found
        .iter()
        .map(|found| Hit {
            keys: Vec::new(),
            score: found.score,
            address: found.address,
            global: found.global,
            target,
            rescored: 0,
        })
        .collect();
    let request = SearchRequest {
        sort: Vec::new(),
        ..request.clone()
    };
    let mut markers = Markers::of(&request);
    let mut shown = hits
        .iter()
        .map(|hit| render_hit(targets, &request, &[], hit, false, &mut markers))
        .collect::<Result<Vec<Value>, _>>()?;
    annotate::add(targets, &request, &hits, 0, &mut shown)?;
    let completed = found
        .into_iter()
        .zip(shown)
        .map(|(found, shown)| Completed {
            text: found.text,
            score: found.score,
            shown: shown.to_string(),
        });
    Ok(completed.collect())
}

impl Completion {
    /// The entry of `suggestion` in the answer, from the options of each shard.
    pub fn entry(&self, suggestion: &Suggestion, shards: Vec<Vec<Completed>>) -> Value {
        let mut all: Vec<Completed> = shards.into_iter().flatten().collect();
        // Those of the same score and text stay in the order of their shards.
        all.sort_by(|a, b| {
            let texts = || a.text.cmp(&b.text);
            b.score.total_cmp(&a.score).then_with(texts)
        });
        if self.skip_duplicates {
            let mut seen = std::collections::HashSet::new();
            all.retain(|option| seen.insert(option.text.clone()));
        }
        all.truncate(suggestion.shape.size());
        let options = all.into_iter().map(|option| {
            let mut shown = Map::new();
            shown.insert("text".to_owned(), option.text.into());
            if let Ok(Value::Object(hit)) = serde_json::from_str(&option.shown) {
                shown.extend(hit);
            }
            Value::Object(shown)
        });
        let options: Vec<Value> = options.collect();
        let text = suggestion.text.as_deref().unwrap_or_default();
        json!([{"text": text, "offset": 0, "length": units(text), "options": options}])
    }
}

#[cfg(test)]
mod tests;
