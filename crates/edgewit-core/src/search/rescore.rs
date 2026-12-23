//! `rescore`: a second query that scores each shard's best hits again, for queries too slow to run on every match.
//! ADR 0158.
//! <https://docs.opensearch.org/3.10/query-dsl/rescore/>

use std::sync::Arc;

use tantivy::{DocId, query::EnableScoring};

use super::{
    clauses,
    collect::{Collected, Hit, best},
    compile::Context,
    query::{self, Query},
    request::{SortSpec, unknown_key},
    sort::{Key, SortField},
};
use crate::{
    error::{ErrorKind, IndexError},
    json_tree::{Field, Kind, Node},
    stop,
};

/// How many hits are scored again when the request does not say.
const WINDOW: i64 = 10;

/// OpenSearch's name for the parser of a rescorer's `query`.
const PARSER: &str = "query";

/// One rescorer: the best `window` hits of a shard get their score times `query_weight`, joined with that of `query`
/// times `rescore_query_weight` where it matches.
#[derive(Debug, Clone, PartialEq)]
pub struct Rescore {
    pub window: i64,
    pub query: Query,
    pub query_weight: f32,
    pub rescore_query_weight: f32,
    pub mode: Mode,
}

/// `score_mode`: how the two scores become one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Avg,
    Max,
    Min,
    Total,
    Multiply,
}

impl Mode {
    fn parse(text: &str) -> Result<Self, IndexError> {
        Ok(match text.to_lowercase().as_str() {
            "avg" => Self::Avg,
            "max" => Self::Max,
            "min" => Self::Min,
            "total" => Self::Total,
            "multiply" => Self::Multiply,
            _ => {
                let reason = format!("illegal score_mode [{text}]");
                return Err(IndexError::illegal_argument(reason));
            }
        })
    }

    #[must_use]
    pub fn join(self, first: f32, second: f32) -> f32 {
        match self {
            Self::Avg => first.midpoint(second),
            Self::Max => first.max(second),
            Self::Min => first.min(second),
            Self::Total => first + second,
            Self::Multiply => first * second,
        }
    }

    /// Its name in an explanation.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Avg => "avg",
            Self::Max => "max",
            Self::Min => "min",
            Self::Total => "sum",
            Self::Multiply => "product",
        }
    }
}

/// Parses the body's `rescore`: one rescorer, or a list that runs in order.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` and `x_content_parse_exception`, and those of the queries.
pub fn parse(field: &Field) -> Result<Vec<Rescore>, IndexError> {
    match &field.value.kind {
        Kind::Object(_) => Ok(vec![one(&field.value)?]),
        Kind::Array(items) => items.iter().map(one).collect(),
        _ => Err(unknown_key(field)),
    }
}

fn one(node: &Node) -> Result<Rescore, IndexError> {
    let Some(fields) = node.fields() else {
        let reason = format!("unexpected token [{}] after [null]", node.token());
        return Err(IndexError::parsing(reason, node.pos));
    };
    let (mut window, mut rescore) = (WINDOW, None);
    for field in fields {
        let name = field.name.as_str();
        match &field.value.kind {
            Kind::Array(_) => {
                return Err(IndexError::parsing(
                    format!("unexpected token [START_ARRAY] after [{name}]"),
                    field.value.pos,
                ));
            }
            Kind::Object(params) if name == PARSER => rescore = Some(by_query(params)?),
            Kind::Object(_) => {
                let pos = field.value.pos;
                return Err(IndexError::of(
                    ErrorKind::NamedObjectNotFoundException,
                    format!("[{}:{}] unknown field [{name}]", pos.line, pos.col),
                ));
            }
            _ if name == "window_size" => window = whole(field)?,
            _ => {
                let reason = format!("rescore doesn't support [{name}]");
                return Err(IndexError::parsing(reason, field.value.pos));
            }
        }
    }
    let rescore = rescore.ok_or_else(|| IndexError::parsing("missing rescore type", node.end))?;
    Ok(Rescore { window, ..rescore })
}

/// `window_size`: a number without its fraction, or a text that holds one.
pub(super) fn whole(field: &Field) -> Result<i64, IndexError> {
    let text = match &field.value.kind {
        Kind::Number(number) => number.to_string(),
        Kind::String(text) => text.clone(),
        _ => return Err(unknown_key(field)),
    };
    let digits = text.split('.').next().unwrap_or_default();
    let number = digits.parse::<i32>();
    number
        .map(i64::from)
        .map_err(|_| IndexError::number_format(&text))
}

fn by_query(params: &[Field]) -> Result<Rescore, IndexError> {
    let mut rescore = Rescore {
        window: WINDOW,
        query: Query::MatchNone,
        query_weight: 1.0,
        rescore_query_weight: 1.0,
        mode: Mode::Total,
    };
    let mut given = false;
    for field in params {
        match (field.name.as_str(), &field.value.kind) {
            ("rescore_query", Kind::Object(_)) => {
                rescore.query = query::parse(&field.value).map_err(|err| refused(field, err))?;
                given = true;
            }
            ("query_weight", Kind::Number(_) | Kind::String(_)) => {
                rescore.query_weight = weight(field)?;
            }
            ("rescore_query_weight", Kind::Number(_) | Kind::String(_)) => {
                rescore.rescore_query_weight = weight(field)?;
            }
            ("score_mode", Kind::String(mode)) => {
                rescore.mode = Mode::parse(mode).map_err(|err| refused(field, err))?;
            }
            (
                name @ ("rescore_query" | "query_weight" | "rescore_query_weight" | "score_mode"),
                _,
            ) => {
                let what = format!(
                    "{name} doesn't support values of type: {}",
                    field.value.token()
                );
                return Err(IndexError::x_content(field.value.pos, PARSER, &what, None));
            }
            (name, _) => {
                let what = format!("unknown field [{name}]");
                return Err(IndexError::x_content(field.pos, PARSER, &what, None));
            }
        }
    }
    if !given {
        return Err(IndexError::illegal_argument("rescore_query cannot be null"));
    }
    Ok(rescore)
}

fn weight(field: &Field) -> Result<f32, IndexError> {
    query::float(PARSER, field).map_err(|err| refused(field, err))
}

fn refused(field: &Field, cause: IndexError) -> IndexError {
    let what = format!("failed to parse field [{}]", field.name);
    let pos = cause.position().unwrap_or(field.value.pos);
    IndexError::x_content(pos, PARSER, &what, Some(cause))
}

/// Refuses what cannot be scored again.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for hits in another order than their score, and for a window outside of
/// 0 to the index's `max_rescore_window`.
pub fn check(rescores: &[Rescore], sort: &[SortSpec], ctx: &Context<'_>) -> Result<(), IndexError> {
    if rescores.is_empty() {
        return Ok(());
    }
    let by_score = |spec: &SortSpec| spec.field == "_score" && spec.descending;
    if !matches!(sort, []) && !matches!(sort, [only] if by_score(only)) {
        return Err(IndexError::illegal_argument(
            "Cannot use [sort] option in conjunction with [rescore].",
        ));
    }
    let limit = ctx.limits.rescore_window();
    for Rescore { window, .. } in rescores {
        if *window < 0 {
            return Err(IndexError::illegal_argument(format!(
                "Rescore window [{window}] cannot be negative."
            )));
        }
        if u64::try_from(*window).unwrap_or(0) > limit {
            return Err(IndexError::illegal_argument(format!(
                "Rescore window [{window}] is too large. It must be less than [{limit}]. This prevents allocating \
                 massive heaps for storing the results to be rescored. This limit can be set by changing the \
                 [index.max_rescore_window] index level setting."
            )));
        }
    }
    Ok(())
}

/// How many hits a shard finds for `rescores` to score, when `keep` are asked for.
#[must_use]
pub fn needed(rescores: &[Rescore], keep: usize) -> usize {
    if keep == 0 {
        return 0;
    }
    rescores.iter().map(size).fold(keep, usize::max)
}

fn size(rescore: &Rescore) -> usize {
    usize::try_from(rescore.window).unwrap_or(0)
}

/// Scores the hits in `collected`, best first, again with each of `rescores`, and leaves the best `keep`.
///
/// # Errors
///
/// Those of the queries.
pub fn run(
    rescores: &[Rescore],
    collected: &mut Collected,
    (fields, keep): (&Arc<Vec<SortField>>, usize),
    ctx: &Context<'_>,
) -> Result<(), IndexError> {
    for (step, rescore) in (0..).zip(rescores) {
        let query = clauses::compile(&rescore.query, ctx)?;
        let weight = query
            .weight(EnableScoring::enabled_from_searcher(ctx.searcher))
            .map_err(io)?;
        let window = size(rescore).min(collected.hits.len());
        for hit in &mut collected.hits {
            hit.score *= rescore.query_weight;
        }
        let mut again: Vec<&mut Hit> = collected.hits.iter_mut().take(window).collect();
        again.sort_by_key(|hit| hit.address);
        for hits in again.chunk_by_mut(|a, b| a.address.segment_ord == b.address.segment_ord) {
            stop::check()?;
            let Some(segment) = hits.first().map(|hit| hit.address.segment_ord) else {
                continue;
            };
            let mut scorer = weight
                .scorer(ctx.searcher.segment_reader(segment), 1.0)
                .map_err(io)?;
            for hit in hits {
                hit.rescored |= 1_u32.unbounded_shl(step);
                let doc: DocId = hit.address.doc_id;
                if scorer.doc() < doc {
                    scorer.seek(doc);
                }
                if scorer.doc() == doc {
                    let second = scorer.score() * rescore.rescore_query_weight;
                    hit.score = rescore.mode.join(hit.score, second);
                }
            }
        }
        for hit in &mut collected.hits {
            hit.keys = vec![Key::Score(hit.score)];
        }
        best(fields, &mut collected.hits, usize::MAX);
        collected.max_score = collected.hits.first().map(|hit| hit.score);
    }
    collected.hits.truncate(keep);
    Ok(())
}

pub(super) fn io(err: tantivy::TantivyError) -> IndexError {
    IndexError::from(std::io::Error::other(err))
}

#[cfg(test)]
mod tests;
