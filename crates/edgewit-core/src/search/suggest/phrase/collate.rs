//! `collate`: a suggestion is kept only when a query with it finds a document, or is shown with whether it does.
//! <https://docs.opensearch.org/3.10/search-plugins/searching-data/did-you-mean/#checking-suggestions-against-a-query>

use serde_json::{Map, Value};
use tantivy::{Searcher, TERMINATED, query::EnableScoring};

use crate::{
    date_math,
    error::{ErrorKind, IndexError},
    json_tree::{Field, Kind},
    mustache::{Escape, Limits, Template},
    painless::{self, Definition},
    scripts::MUSTACHE,
    search::{
        compile::{Context, compile},
        query,
        request::first_value,
        rescore::io,
    },
    search_template::Script as Source,
    stop::Pace,
};

/// OpenSearch's context for scripts that write text.
const TEMPLATE: &str = "template";

/// The options of `collate`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Collate {
    /// The template of the query; without one every suggestion is kept.
    pub query: Option<Definition>,
    params: Map<String, Value>,
    /// Whether suggestions that find nothing are shown too.
    pub prune: bool,
}

impl Collate {
    /// Reads the options `params`.
    ///
    /// # Errors
    ///
    /// OpenSearch's `parsing_exception` for an unknown option or a `prune` that is no boolean, and those of its scripts.
    pub fn parse(params: &[Field]) -> Result<Self, IndexError> {
        let mut collate = Self::default();
        for field in params {
            let value = &field.value;
            let refused = |reason: String| Err(IndexError::parsing(reason, value.pos));
            match (field.name.as_str(), &value.kind) {
                ("query", _) => {
                    let query = painless::read_as(value, MUSTACHE);
                    collate.query = Some(query.map_err(|why| *why.error)?);
                }
                ("params", _) => {
                    if let Value::Object(params) = value.to_value() {
                        collate.params = params;
                    }
                }
                ("prune", Kind::Bool(prune)) => collate.prune = *prune,
                ("prune", Kind::String(text)) if text == "true" || text == "false" => {
                    collate.prune = text == "true";
                }
                ("prune", _) => {
                    let reason =
                        "suggester[phrase][collate] prune must be either 'true' or 'false'";
                    return refused(reason.to_owned());
                }
                (name, _) => {
                    return refused(format!(
                        "suggester[phrase][collate] doesn't support field [{name}]"
                    ));
                }
            }
        }
        Ok(collate)
    }

    /// The check of suggestions on the shard of `ctx`; `None` without a query.
    ///
    /// # Errors
    ///
    /// OpenSearch's `script_exception` for a template with a mistake.
    pub fn on<'a>(&'a self, ctx: &'a Context<'a>) -> Result<Option<Check<'a>>, IndexError> {
        let Some(query) = &self.query else {
            return Ok(None);
        };
        Ok(Some(Check {
            template: template(ctx, query)?,
            params: self.params.clone(),
            ctx,
        }))
    }
}

/// The template that `script` is, one of the stored ones of `ctx` if it names one.
fn template(ctx: &Context<'_>, script: &Definition) -> Result<Template, IndexError> {
    if script.is_stored() {
        // Another one may be stored under the name the next time.
        date_math::reads_now();
    }
    let source = match script.template() {
        Source::Stored(id) => {
            let scripts = ctx.names.meta.scripts.0.as_ref();
            let stored = scripts.map(|scripts| scripts.get(&id)).transpose()?;
            if let Some(stored) = stored.flatten() {
                return stored.template();
            }
            return Err(script.text().err().unwrap_or_else(|| {
                IndexError::of(
                    ErrorKind::ResourceNotFoundException,
                    "unable to find script",
                )
            }));
        }
        Source::Inline(source) => source,
    };
    if script.lang() != MUSTACHE {
        script.source(TEMPLATE)?;
        return Err(IndexError::illegal_argument(format!(
            "Edgewit runs no painless scripts for the context [{TEMPLATE}]"
        )));
    }
    Template::parse(&source, Escape::Json)
}

/// [`Collate`] on a shard.
pub struct Check<'a> {
    template: Template,
    params: Map<String, Value>,
    ctx: &'a Context<'a>,
}

impl Check<'_> {
    /// Whether the query finds a document with `suggestion`.
    ///
    /// # Errors
    ///
    /// Those of a search with the query.
    pub fn finds(&mut self, suggestion: &str) -> Result<bool, IndexError> {
        self.params
            .insert("suggestion".to_owned(), suggestion.into());
        let model = Value::Object(std::mem::take(&mut self.params));
        let text = self.template.render(&model, Limits::SEARCH);
        if let Value::Object(params) = model {
            self.params = params;
        }
        let node = first_value(&text?)
            .ok()
            .flatten()
            .filter(|node| node.fields().is_some());
        let node = node.ok_or_else(|| {
            IndexError::of(
                ErrorKind::XContentParseException,
                "Failed to derive xcontent",
            )
        })?;
        self.exists(&query::parse(&node)?)
    }

    fn exists(&self, query: &query::Query) -> Result<bool, IndexError> {
        let query = compile(query, self.ctx)?;
        any(query.as_ref(), self.ctx.searcher).map_err(io)
    }
}

/// Whether `query` matches a document that is not deleted.
fn any(query: &dyn tantivy::query::Query, searcher: &Searcher) -> tantivy::Result<bool> {
    let weight = query.weight(EnableScoring::disabled_from_searcher(searcher))?;
    let mut pace = Pace::default();
    for reader in searcher.segment_readers() {
        let alive = reader.alive_bitset();
        let mut scorer = weight.scorer(reader, 1.0)?;
        let mut doc = scorer.doc();
        while doc != TERMINATED && !pace.late() {
            if alive.is_none_or(|alive| alive.is_alive(doc)) {
                return Ok(true);
            }
            doc = scorer.advance();
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests;
