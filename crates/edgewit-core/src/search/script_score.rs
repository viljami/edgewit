//! `script_score`: the documents of a query, scored by a script. It is in painless (ADR 0488), or `knn_score` of the language
//! `knn`, which scores a document by how near its vector is (ADR 0187).
//! <https://docs.opensearch.org/3.10/vector-search/vector-search-techniques/knn-score-script/>

use std::borrow::Cow;

use serde_json::{Map, Value};
use tantivy::{DocAddress, query::EnableScoring};

use super::{
    boolean::scores,
    compile::{self, Compiled, Context},
    gathered::Gathering,
    knn,
    nested::{levels, objects::Objects},
    query::Query,
    uncreated,
};
use crate::{
    error::IndexError,
    fields,
    mapping::{FieldType, KnnField, has_direction},
    painless::Definition,
    vector::{DataType, Space, read, space::Probe},
};

mod painless;
mod parse;

pub use parse::parse;

/// A parsed `script_score` query.
#[derive(Debug, Clone, PartialEq)]
pub struct ScriptScore {
    pub query: Query,
    pub script: Runs,
    /// The least score of a document that matches, before the boost.
    pub min_score: Option<f32>,
    pub boost: f32,
}

/// The script that runs.
#[derive(Debug, Clone, PartialEq)]
pub enum Runs {
    /// One of the language `knn`.
    Knn(Script),
    Painless(Definition),
}

impl Runs {
    /// How the query is described after the one inside.
    #[must_use]
    pub fn shown(&self) -> String {
        match self {
            Self::Knn(script) => script.source.clone(),
            Self::Painless(script) => format!("script: {{{}}}", script.shown()),
        }
    }
}

impl ScriptScore {
    /// Whether it is in painless, not in the language `knn`.
    #[must_use]
    pub const fn is_painless(&self) -> bool {
        matches!(self.script, Runs::Painless(_))
    }
}

/// A script of the language `knn`.
#[derive(Debug, Clone, PartialEq)]
pub struct Script {
    pub lang: String,
    pub source: String,
    pub params: Map<String, Value>,
}

impl Script {
    /// The text that the script has as its parameter `name`.
    #[must_use]
    pub fn param(&self, name: &str) -> Option<&str> {
        self.params.get(name).and_then(Value::as_str)
    }
}

/// `query` on a shard, or on the objects of a `nested` field.
///
/// # Errors
///
/// OpenSearch's `query_shard_exception` for a script that is not there and for parameters that do not fit it, and those of
/// the query inside.
pub fn compile(ctx: &Context<'_>, query: &ScriptScore) -> Result<Compiled, IndexError> {
    let script = match &query.script {
        Runs::Painless(script) => return painless::compile(ctx, query, script),
        Runs::Knn(script) => script,
    };
    let compiled = scored(ctx, query, script);
    knn::usage::NODE.script(compiled.is_err());
    compiled
}

fn scored(ctx: &Context<'_>, query: &ScriptScore, script: &Script) -> Result<Compiled, IndexError> {
    if script.source != "knn_score" {
        let why = format!("Unknown script name {}", script.source);
        return Err(IndexError::illegal_argument(why));
    }
    let refused = |err: IndexError| uncreated::by(ctx, err);
    let mut found = Gathering::new(ctx.searcher, "knn_score");
    let (path, field, space, vector) = target(ctx, script).map_err(refused)?;
    let probe = Probe::new(space, vector);
    let inner = compile::compile(&query.query, &ctx.unscored())?;
    // The vectors of a `nested` field are those of its objects alone.
    let owner = levels(ctx.mappings, "", &path).last().copied();
    let distances = if owner == ctx.nesting.scope().map(Objects::path) {
        knn::distances(ctx, (&path, field), &probe, &inner)?
    } else {
        Vec::new()
    };
    let mut distances = distances.into_iter().peekable();
    let io = |err: tantivy::TantivyError| IndexError::from(std::io::Error::other(err));
    let scoring = EnableScoring::disabled_from_searcher(ctx.searcher);
    let weight = inner.weight(scoring).map_err(io)?;
    for (segment, reader) in (0..).zip(ctx.searcher.segment_readers()) {
        for (doc, _) in scores(weight.as_ref(), reader, 1.0).map_err(io)? {
            let at = DocAddress::new(segment, doc);
            let distance = distances.next_if(|(near, _)| *near == at);
            // One without a vector scores 0.
            let score = distance.map_or(0.0, |(_, distance)| space.score(distance));
            if query.min_score.is_none_or(|least| score >= least) {
                found.add(at, score * query.boost);
            }
        }
    }
    Ok(Box::new(found.finish()?))
}

/// The field at its path, the space and the vector that `script` names.
type Target<'a> = (Cow<'a, str>, &'a KnnField, Space, Vec<f32>);

fn target<'a>(ctx: &Context<'a>, script: &'a Script) -> Result<Target<'a>, IndexError> {
    let refused = |why: String| Err(IndexError::illegal_argument(why));
    if script.params.is_empty() {
        return refused("Missing parameter [field]".to_owned());
    }
    for name in ["space_type", "field", "query_value"] {
        if script.params.get(name).is_none_or(Value::is_null) {
            return refused(format!("Missing parameter [{name}]"));
        }
    }
    let name = script.param("field").unwrap_or_default();
    let name = ctx.mappings.target(name);
    let space = script.param("space_type").unwrap_or_default();
    if space.eq_ignore_ascii_case("hammingbit") {
        return refused("The space type [hammingbit] is not supported by Edgewit".to_owned());
    }
    let Some(space) = Space::named(space) else {
        return refused(
            "Invalid space type. Please refer to the available space types.".to_owned(),
        );
    };
    let unfit = format!("Incompatible field_type for {} space. The", space.name());
    let Some(FieldType::Knn(field)) = fields::lookup(ctx.mappings, &name) else {
        return refused(format!("{unfit} field type must be knn_vector."));
    };
    let ready = field.ready();
    ready.map_err(|err| IndexError::illegal_argument(err.reason))?;
    if !space.measures(field.data_type()) {
        let types = if space == Space::Hamming {
            "BINARY"
        } else {
            "FLOAT, BYTE, HALF_FLOAT"
        };
        let given = field.data_type().name().to_uppercase();
        return refused(format!(
            "{unfit} data type should be [{types}] but got {given}"
        ));
    }
    let vector = vector(field, &script.params["query_value"])?;
    if space == Space::Cosine {
        has_direction(&vector)?;
    }
    Ok((name, field, space, vector))
}

/// The vector `value` to measure those of `field` from.
fn vector(field: &KnnField, value: &Value) -> Result<Vec<f32>, IndexError> {
    let Some(items) = value.as_array() else {
        return Err(IndexError::illegal_argument(
            "[query_value] must be a list of numbers",
        ));
    };
    let expected = field.data_type().length(field.dimension());
    if items.len() != expected {
        return Err(IndexError::illegal_argument(format!(
            "Object's length={} does not match the expected length={expected}.",
            items.len()
        )));
    }
    let number = |item: &Value| {
        let number = read::number(item)?;
        match field.data_type() {
            // Nothing is near one that is not finite.
            DataType::Float => Ok(number),
            data_type => read::check(data_type, number),
        }
    };
    items.iter().map(number).collect()
}

#[cfg(test)]
mod tests;
