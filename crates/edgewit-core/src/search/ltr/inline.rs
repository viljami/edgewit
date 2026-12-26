//! `ltr`: a model of `RankLib` and its features, all in the request.

use std::sync::Arc;

use edgewit_ltr::ranker::Ranker;

use super::{
    Ltr, error,
    ranked::{Feature, Of, Ranked},
    text, unfit, unknown,
};
use crate::{
    error::IndexError,
    json_tree::{Field, Kind, Node},
    search::{
        named,
        query::{self, Query, object},
    },
};

pub const NAME: &str = "ltr";

/// The language of the model.
const RANKLIB: &str = "ranklib";

/// Parses `{"model": {"source": "…"}, "features": [{"match": {…}}]}`.
pub(super) fn parse(body: &Node) -> Result<Query, IndexError> {
    let (mut model, mut features, mut boost) = (None, Vec::new(), 1.0);
    for field in object(NAME, body)? {
        match (field.name.as_str(), &field.value.kind) {
            ("model", _) => model = Some(source(field)?),
            ("features", Kind::Array(items)) => {
                features = items.iter().map(feature).collect::<Result<_, _>>()?;
            }
            ("features", Kind::Object(_)) => features = vec![feature(&field.value)?],
            ("features", _) => return Err(unfit(NAME, field)),
            ("boost", _) => boost = query::boost(NAME, &field.value)?,
            ("_name", _) => {}
            _ => return Err(unknown(NAME, field)),
        }
    }
    let Some(model) = model else {
        let why = "[ltr] query requires a model, none specified";
        return Err(IndexError::parsing(why, body.end));
    };
    if features.is_empty() {
        return Ok(Query::MatchAll { boost: 1.0 });
    }
    let ranker = Ranker::ranklib(&model, features.len());
    Ok(Query::Ltr(Box::new(match ranker {
        Ok(ranker) => Ltr::Ranked(Ranked {
            features,
            ranker: Arc::new(ranker),
            boost,
        }),
        Err(why) => Ltr::Refused(error(why)),
    })))
}

/// A feature, whose name is that of the query.
fn feature(node: &Node) -> Result<Feature, IndexError> {
    let (query, found) = named::collecting(|| query::parse(node));
    let query = query?;
    named::share(&found);
    let own = found.last().filter(|named| named.query == query);
    Ok(Feature {
        name: own.map(|named| named.name.clone()),
        of: Of::Query(Box::new(query)),
    })
}

/// The text of the model, which is a script to OpenSearch.
fn source(field: &Field) -> Result<String, IndexError> {
    let Some(params) = field.value.fields() else {
        return text(NAME, field);
    };
    let mut source = None;
    for param in params {
        match (param.name.as_str(), &param.value.kind) {
            ("source" | "inline", Kind::String(text)) => source = Some(text.clone()),
            ("lang", Kind::String(lang)) if lang == RANKLIB => {}
            ("lang", Kind::String(lang)) => {
                let why = format!("script_lang not supported [{lang}]");
                return Err(IndexError::illegal_argument(why));
            }
            ("params", Kind::Object(params)) if params.is_empty() => {}
            _ => return Err(unknown("script", param)),
        }
    }
    source.ok_or_else(|| {
        let why = "must specify either [source] for an inline script or [id] for a stored script";
        IndexError::illegal_argument(why)
    })
}
