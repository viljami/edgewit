//! The parameters of a `terms` aggregation.
//! <https://docs.opensearch.org/3.10/aggregations/bucket/terms/>

use super::{
    body::{flag, text, unknown, whole},
    include::{self, IncludeExclude},
    order as orders,
    rare_terms::Rare,
    request::{Agg, AggKind, Order},
};
use crate::{
    error::{ErrorKind, IndexError},
    json_tree::Field,
    settings::Limits,
};

/// What a `terms` aggregation takes beyond its size, order and least count.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Options {
    pub picks: Option<IncludeExclude>,
    /// `show_term_doc_count_error`: every bucket shows how far off its count may be, which is 0.
    pub shows_error: bool,
    /// `execution_hint`, which changes nothing but must be one OpenSearch knows.
    pub hint: Option<String>,
}

impl Options {
    /// Refuses what OpenSearch refuses once it has the index.
    ///
    /// # Errors
    ///
    /// Its `illegal_argument_exception` for an unknown `execution_hint`, or a regular expression that is too long.
    pub fn check(&self, limits: &Limits) -> Result<(), IndexError> {
        check_hint(self.hint.as_deref())?;
        self.picks
            .as_ref()
            .map_or(Ok(()), |picks| picks.check_length(limits))
    }
}

/// Refuses an `execution_hint` that OpenSearch does not know.
///
/// # Errors
///
/// Its `illegal_argument_exception`.
pub(super) fn check_hint(hint: Option<&str>) -> Result<(), IndexError> {
    match hint {
        None | Some("map" | "global_ordinals") => Ok(()),
        Some(hint) => Err(IndexError::illegal_argument(format!(
            "Unknown `execution_hint`: [{hint}], expected any of [map, global_ordinals]"
        ))),
    }
}

/// Refuses what the limits of an index do not allow in `aggs`, at any depth.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception`.
pub fn check(aggs: &[Agg], limits: &Limits) -> Result<(), IndexError> {
    for agg in aggs {
        match &agg.kind {
            AggKind::Terms { options, .. } => options.check(limits)?,
            AggKind::RareTerms(Rare {
                picks: Some(picks), ..
            }) => picks.check_length(limits)?,
            AggKind::Significant(asked) => asked.check(limits)?,
            _ => super::adjacency::check(agg, limits)?,
        }
        check(&agg.subs, limits)?;
    }
    Ok(())
}

/// The parameters in `fields`.
///
/// # Errors
///
/// OpenSearch's `x_content_parse_exception` for an unknown or invalid one.
pub fn parse(fields: &[&Field]) -> Result<AggKind, IndexError> {
    let mut size = 10;
    let mut min_doc_count = 1;
    let mut order = vec![Order::Count { ascending: false }];
    let mut options = Options::default();
    for field in fields {
        match field.name.as_str() {
            "size" => size = usize::try_from(whole("terms", field, 1)?).unwrap_or(usize::MAX),
            "min_doc_count" => min_doc_count = whole("terms", field, 0)?,
            "order" => order = orders::parse("terms", field)?,
            "include" | "exclude" => {
                options.picks = include::parse("terms", options.picks.take(), field)?;
            }
            "show_term_doc_count_error" => options.shows_error = flag("terms", field)?,
            "execution_hint" => options.hint = Some(text("terms", field)?),
            "collect_mode" => {
                let mode = text("terms", field)?;
                if !matches!(mode.as_str(), "depth_first" | "breadth_first") {
                    let cause = IndexError::of(
                        ErrorKind::ParseException,
                        format!("no [collect_mode] found for value [{mode}]"),
                    );
                    let what = "failed to parse field [collect_mode]";
                    let err =
                        IndexError::x_content(field.value.pos, "terms", what, Some(cause.clone()));
                    return Err(err.rooted_in(cause));
                }
            }
            "shard_min_doc_count" => {
                whole("terms", field, 0)?;
            }
            "value_type" => {
                text("terms", field)?;
            }
            "shard_size" => {}
            _ => return Err(unknown("terms", field)),
        }
    }
    Ok(AggKind::Terms {
        size,
        min_doc_count,
        order,
        options: Box::new(options),
    })
}

#[cfg(test)]
mod tests;
