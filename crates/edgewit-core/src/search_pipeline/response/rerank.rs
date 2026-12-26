//! `rerank` (ADR 0343): gives the hits other scores and sorts them by those. The scores are what a model says of the
//! search's text and that of each hit, or a number that the hits have.
//! <https://docs.opensearch.org/3.10/search-plugins/search-pipelines/rerank-processor/>

mod question;
mod source;

use serde_json::Value;

use super::{Context, Step, hits, remade};
use crate::{
    error::{ErrorKind, IndexError},
    ingest::{config::Config, java, models::Wish},
    search::sort::score_value,
};

/// The kinds, in the order in which OpenSearch lists them.
const KINDS: [&str; 2] = ["ml_opensearch", "by_field"];

const CONTEXT: &str = "context";
const DOCUMENT_FIELDS: &str = "document_fields";

/// `plugins.neural_search.reranker_max_document_fields`, which nobody can change in a running node.
const MOST_FIELDS: usize = 50;

/// Where the scores come from.
#[derive(Debug)]
pub enum Rerank {
    Model {
        model: String,
        /// Whose values together are the text of a hit; `None` for a pipeline that does not say, which OpenSearch only
        /// refuses when it runs.
        fields: Option<Vec<String>>,
    },
    Field {
        target: String,
        is_removed: bool,
        /// Where the score goes that the hit had.
        previous: Option<String>,
    },
}

/// Reads the options of the processor.
pub(super) fn parse(config: &mut Config) -> Result<Rerank, IndexError> {
    let mut given = KINDS
        .iter()
        .filter_map(|kind| Some((*kind, config.take(kind)?)));
    let (kind, options) = given.next().ok_or_else(|| {
        IndexError::illegal_argument(format!(
            "No rerank type found. Possible rerank types are: [{}]",
            KINDS.join(", ")
        ))
    })?;
    if given.next().is_some() {
        return Err(IndexError::illegal_argument(
            "Multiple rerank types found: [by_field, ml_opensearch]. Only one is permitted.",
        ));
    }
    let is_model = kind == KINDS[0];
    let fields = if is_model { fields(config)? } else { None };
    let Value::Object(options) = options else {
        let kind_of = java::type_name(&options);
        let reason = format!("[{kind}] property isn't a map, but of type [{kind_of}]");
        return Err(config.error(Some(kind), reason));
    };
    // As in OpenSearch, nobody looks at options that there are not.
    let mut options = Config::new(config.kind(), config.tag().map(str::to_owned), options);
    if is_model {
        let model = options.string("model_id")?;
        return Ok(Rerank::Model { model, fields });
    }
    let target = options.string("target_field")?;
    let is_removed = options.boolean("remove_target_field", false)?;
    let is_kept = options.boolean("keep_previous_score", false)?;
    let previous = options.opt_string("previous_score_field")?;
    Ok(Rerank::Field {
        target,
        is_removed,
        previous: is_kept.then(|| previous.unwrap_or_else(|| "previous_score".to_owned())),
    })
}

/// The `document_fields` in the `context` of `config`.
fn fields(config: &mut Config) -> Result<Option<Vec<String>>, IndexError> {
    let mut context = config.map(CONTEXT)?;
    let fields = context.remove(DOCUMENT_FIELDS);
    if let Some(other) = context.keys().next() {
        let reason = format!("unrecognized context field: {other}");
        return Err(IndexError::illegal_argument(reason));
    }
    let Some(fields) = fields else {
        return Ok(None);
    };
    let names = fields.as_array().and_then(|fields| {
        let names = fields.iter().map(|name| name.as_str().map(str::to_owned));
        names.collect::<Option<Vec<_>>>()
    });
    let mistake = match names {
        None => "must be a list of field names".to_owned(),
        Some(names) if names.is_empty() => "must be nonempty".to_owned(),
        Some(names) if names.len() > MOST_FIELDS => format!(
            "must not contain more than {MOST_FIELDS} fields. Configure by setting \
             plugins.neural_search.reranker_max_document_fields"
        ),
        Some(names) => return Ok(Some(names)),
    };
    let reason = format!("{DOCUMENT_FIELDS} {mistake}");
    Err(IndexError::illegal_argument(reason))
}

impl Step for Rerank {
    fn run(&self, answer: &mut Value, context: &mut Context<'_>) -> Result<(), IndexError> {
        if hits(answer).is_empty() {
            return Ok(());
        }
        let scores = match self {
            Self::Model { model, fields } => {
                match asked(model, fields.as_deref(), hits(answer), context)? {
                    Some(scores) => scores,
                    None => return Ok(()),
                }
            }
            Self::Field {
                target,
                is_removed,
                previous,
            } => {
                let hits = hits(answer);
                let scores = hits.iter().map(|hit| number(hit, target));
                let scores = scores.collect::<Result<Vec<f32>, _>>()?;
                for hit in hits {
                    let score = hit["_score"].clone();
                    let Value::Object(source) = &mut hit["_source"] else {
                        continue;
                    };
                    if let Some(previous) = previous {
                        source.insert(previous.clone(), score);
                    }
                    if *is_removed {
                        source::remove(source, target);
                    }
                }
                scores
            }
        };
        sort(answer, &scores);
        Ok(())
    }
}

/// Gives the hits of `answer` their `scores`, and sorts them by those.
fn sort(answer: &mut Value, scores: &[f32]) {
    let mut best = None;
    if let Value::Array(hits) = &mut answer["hits"]["hits"] {
        let mut sorted: Vec<(f32, Value)> = scores.iter().copied().zip(hits.drain(..)).collect();
        sorted.sort_by(|(one, _), (other, _)| other.total_cmp(one));
        best = sorted.first().map(|(score, _)| *score);
        hits.extend(sorted.into_iter().map(|(score, mut hit)| {
            hit["_score"] = score_value(score);
            hit
        }));
    }
    answer["hits"]["max_score"] = best.map_or(Value::Null, score_value);
    remade(answer);
}

fn illegal_state(reason: String) -> IndexError {
    IndexError::of(ErrorKind::IllegalStateException, reason)
}

/// What `model` says of the text of the search and those of `hits`; `None` when it has to be asked first.
fn asked(
    model: &str,
    fields: Option<&[String]>,
    hits: &[Value],
    context: &mut Context<'_>,
) -> Result<Option<Vec<f32>>, IndexError> {
    let question = question::read(context.search)?;
    let fields = fields.ok_or_else(|| {
        illegal_state(format!(
            "No document context found! Perhaps \"{CONTEXT}.{DOCUMENT_FIELDS}\" is missing from the pipeline definition?"
        ))
    })?;
    let texts: Vec<String> = hits
        .iter()
        .map(|hit| fields.iter().map(|field| text(hit, field)).collect())
        .collect();
    let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
    let Some(answers) = context
        .models
        .answers(model, Wish::Score(question), &texts, 1)?
    else {
        return Ok(None);
    };
    let scores = answers.iter().map(|answer| {
        let score = java::to_string(answer).parse::<f32>();
        score.map_err(|_| illegal_state(format!("the model [{model}] gave [{answer}] as a score")))
    });
    scores.collect::<Result<_, _>>().map(Some)
}

/// What `hit` has in `field`; nothing when it does not have it.
fn text(hit: &Value, field: &str) -> String {
    if let Some(shown) = hit["fields"].get(field) {
        return java::to_string(shown.get(0).unwrap_or(&Value::Null));
    }
    let source = hit["_source"].as_object();
    match source.and_then(|source| source::value(source, field)) {
        Some(Value::Array(values)) => {
            let values: Vec<String> = values.iter().map(java::to_string).collect();
            values.join(" ")
        }
        Some(value) => java::to_string(&value),
        None => String::new(),
    }
}

/// The number that `hit` has in the field `target`.
fn number(hit: &Value, target: &str) -> Result<f32, IndexError> {
    let id = hit["_id"].as_str().unwrap_or_default();
    let refused = |reason: String| Err(IndexError::illegal_argument(reason));
    let Some(source) = hit["_source"].as_object() else {
        return refused(format!(
            "There is no source field to be able to perform rerank on hit [{id}]"
        ));
    };
    let Some(value) = source::value(source, target) else {
        return refused(format!("The field to rerank by is not found at hit [{id}]"));
    };
    let written = java::to_string(&value);
    let number = match &value {
        Value::Number(_) | Value::String(_) => written.trim().parse::<f32>().ok(),
        _ => None,
    };
    number.ok_or_else(|| {
        let kind = java::type_name(&value);
        let kind = kind.rsplit('.').next().unwrap_or(kind);
        IndexError::illegal_argument(format!(
            "The field mapping to rerank by [{written}] is not Numerical, instead of type [{kind}]"
        ))
    })
}

#[cfg(test)]
mod tests;
