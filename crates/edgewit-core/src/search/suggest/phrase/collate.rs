//! `collate`: a suggestion is kept only when a query with it finds a document, or is shown with whether it does.
//! <https://docs.opensearch.org/3.10/search-plugins/searching-data/did-you-mean/#checking-suggestions-against-a-query>

use serde_json::{Map, Value};
use tantivy::{Searcher, TERMINATED, query::EnableScoring};

use crate::{
    error::{ErrorKind, IndexError},
    json_tree::{Field, Kind, Node},
    mustache::{Escape, Limits, Template},
    search::{
        compile::{Context, compile},
        query,
        request::first_value,
        rescore::io,
    },
    stop::Pace,
};

/// The options of `collate`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Collate {
    /// The template of the query; without one every suggestion is kept.
    pub query: Option<String>,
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
                ("query", _) => collate.query = Some(template(value)?),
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
            template: Template::parse(query, Escape::Json)?,
            params: self.params.clone(),
            ctx,
        }))
    }
}

/// The template that `node` gives: a text, or an object with `source`.
fn template(node: &Node) -> Result<String, IndexError> {
    const PARSER: &str = "script";
    if let Kind::String(text) = &node.kind {
        return Ok(text.clone());
    }
    let Some(fields) = node.fields() else {
        let what = format!("Expected START_OBJECT but was: {}", node.token());
        return Err(IndexError::x_content(node.pos, PARSER, &what, None));
    };
    let mut source = None;
    for field in fields {
        match (field.name.as_str(), &field.value.kind) {
            ("source" | "inline", Kind::String(_) | Kind::Object(_)) => {
                source = Some(field.value.as_text());
            }
            ("lang", Kind::String(lang)) if lang == "mustache" => {}
            // OpenSearch reads the params of `collate` in place of these.
            ("params" | "options", Kind::Object(_)) => {}
            ("id" | "lang", Kind::String(value)) => {
                return Err(IndexError::illegal_argument(format!(
                    "[{}] [{value}] of [collate] is not supported by Edgewit yet: its template is a [source] in mustache",
                    field.name
                )));
            }
            (name, _) => {
                let what = format!("unknown field [{name}]");
                return Err(IndexError::x_content(field.pos, PARSER, &what, None));
            }
        }
    }
    source.ok_or_else(|| {
        IndexError::illegal_argument(
            "must specify either [source] for an inline script or [id] for a stored script",
        )
    })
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
