//! `ltr_log` in the `ext` of a search: what the features of an `sltr` or `ltr` query score in each hit, to learn from. The
//! query has a `_name`, or is a rescorer.
//! <https://docs.opensearch.org/3.10/search-plugins/ltr/logging-features/>

use serde_json::{Map, Value, json};
use tantivy::DocAddress;

use super::{
    Ltr, NAMES, ranked,
    ranked::{Ranked, Seen},
    text, unfit, unknown,
};
use crate::{
    error::IndexError,
    java_hash,
    json_tree::{Field, Kind, Node},
    mapping::Mappings,
    search::{
        aliased,
        compile::Context,
        named::Named,
        profile,
        query::{Query, object},
        rescore::{Rescore, whole},
    },
};

pub const NAME: &str = "ltr_log";

/// The field of a hit with the logs.
pub const SHOWN: &str = "_ltrlog";

/// A log that a search asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Log {
    name: String,
    of: Of,
    /// Whether a feature that does not match is shown as 0.
    missing_as_zero: bool,
}

/// Where the query is whose features are logged.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Of {
    Named(String),
    Rescore(usize),
}

/// Parses `{"log_specs": [{"name": "log", "named_query": "q"}]}`.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for anything else.
pub fn parse(node: &Node) -> Result<Vec<Log>, IndexError> {
    let mut logs = Vec::new();
    for field in object(NAME, node)? {
        match (field.name.as_str(), &field.value.kind) {
            ("log_specs", Kind::Array(items)) => {
                logs = items.iter().map(log).collect::<Result<_, _>>()?;
            }
            ("log_specs", Kind::Object(_)) => logs = vec![log(&field.value)?],
            ("log_specs", _) => return Err(unfit(NAME, field)),
            _ => return Err(unknown(NAME, field)),
        }
    }
    if logs.is_empty() {
        let why = format!("[{NAME}] should define at least one [log_specs]");
        return Err(IndexError::parsing(why, node.end));
    }
    Ok(logs)
}

fn log(node: &Node) -> Result<Log, IndexError> {
    const SPEC: &str = "spec";
    let (mut name, mut named, mut rescore, mut missing_as_zero) = (None, None, None, false);
    for field in object(SPEC, node)? {
        match (field.name.as_str(), &field.value.kind) {
            ("name", _) => name = Some(text(SPEC, field)?),
            ("named_query", _) => named = Some(text(SPEC, field)?),
            ("rescore_index", _) => rescore = Some(index(SPEC, field)?),
            ("missing_as_zero", Kind::Bool(zero)) => missing_as_zero = *zero,
            ("missing_as_zero", _) => return Err(unfit(SPEC, field)),
            _ => return Err(unknown(SPEC, field)),
        }
    }
    let refused = |why: &str| Err(IndexError::parsing(why, node.end));
    let of = match (named, rescore) {
        (None, None) => return refused("Either [named_query] or [rescore_index] must be set."),
        (_, Some(at)) if at < 0 => {
            return refused("[rescore_index] must be a non-negative integer.");
        }
        (Some(named), _) => Of::Named(named),
        (None, Some(at)) => Of::Rescore(usize::try_from(at).unwrap_or(usize::MAX)),
    };
    Ok(Log {
        name: name.unwrap_or_else(|| match &of {
            Of::Named(named) => named.clone(),
            Of::Rescore(at) => format!("rescore[{at}]"),
        }),
        of,
        missing_as_zero,
    })
}

fn index(parser: &str, field: &Field) -> Result<i64, IndexError> {
    match field.value.kind {
        Kind::Number(_) | Kind::String(_) => whole(field),
        _ => Err(unfit(parser, field)),
    }
}

/// What `logs` show of each of the documents at `addresses`, hits of a search with the queries `named` and `rescores`.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for a log of a query that is not there, or that is of another kind.
pub fn of(
    ctx: &Context<'_>,
    logs: &[Log],
    (named, rescores): (&[Named], &[Rescore]),
    addresses: &[DocAddress],
) -> Result<Vec<Map<String, Value>>, IndexError> {
    let is_named = logs.iter().any(|log| matches!(log.of, Of::Named(_)));
    // OpenSearch does not look further then.
    if named.is_empty() && (is_named || rescores.is_empty()) {
        return Ok(Vec::new());
    }
    let mut all: Vec<Map<String, Value>> = vec![Map::new(); addresses.len()];
    let mut logs: Vec<&Log> = logs.iter().collect();
    java_hash::in_map_order(&mut logs, |log| &log.name);
    for log in logs {
        let query = log.query(named, rescores, ctx.mappings)?;
        let query = aliased::on(ctx, query);
        let Some(ranked) = ranked_of(&query) else {
            continue;
        };
        for (entry, seen) in all.iter_mut().zip(ranked::scores(ctx, ranked, addresses)?) {
            entry.insert(log.name.clone(), log.show(ranked, seen));
        }
    }
    Ok(all)
}

fn ranked_of(query: &Query) -> Option<&Ranked> {
    match query {
        Query::Ltr(ltr) => match &**ltr {
            Ltr::Ranked(ranked) => Some(ranked),
            _ => None,
        },
        _ => None,
    }
}

impl Log {
    /// The query whose features it logs.
    fn query<'q>(
        &self,
        named: &'q [Named],
        rescores: &'q [Rescore],
        mappings: &Mappings,
    ) -> Result<&'q Query, IndexError> {
        let refused = |why: String| Err(IndexError::illegal_argument(why));
        let [stored, ..] = NAMES;
        match &self.of {
            Of::Named(name) => {
                let Some(named) = named.iter().find(|named| named.name == *name) else {
                    return refused(format!("No query named [{name}] found"));
                };
                if ranked_of(&named.query).is_some() {
                    return Ok(&named.query);
                }
                let class = profile::class(&named.query, mappings);
                refused(format!(
                    "Query named [{name}] must be a [{stored}] query [{class}] found"
                ))
            }
            Of::Rescore(at) => {
                let Some(rescore) = rescores.get(*at) else {
                    return refused(format!(
                        "rescore index [{at}] is out of bounds, only [{}] rescore context(s) are available",
                        rescores.len()
                    ));
                };
                if ranked_of(&rescore.query).is_some() {
                    return Ok(&rescore.query);
                }
                let class = profile::class(&rescore.query, mappings);
                refused(format!(
                    "Expected a [{stored}] query but found a [{class}] at index [{at}]"
                ))
            }
        }
    }

    /// The scores of the features of a document.
    fn show(&self, ranked: &Ranked, seen: Seen) -> Value {
        let missing = self.missing_as_zero.then_some(0.0);
        let features = ranked.features.iter().zip(seen.scores);
        let features = features.map(|(feature, score)| {
            let mut shown = json!({"name": feature.name});
            if let Some(score) = score.or(missing) {
                shown["value"] = if score.is_nan() {
                    json!("NaN")
                } else {
                    crate::search::sort::score_value(score)
                };
            }
            shown
        });
        let more = seen.more;
        let more = more.map(|more| json!({"name": "extra_logging", "value": more}));
        features.chain(more).collect()
    }
}
