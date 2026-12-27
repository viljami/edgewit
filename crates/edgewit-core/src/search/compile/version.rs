//! Queries on a `version` field (ADR 0390): its terms are versions as they are written, and a range reads the column of
//! their keys.

use std::ops::Bound;

use serde_json::Value;

use super::{
    Compiled, Context, access, constant, joined_term, keywords, range::bounds, shard_error, text,
};
use crate::{
    error::IndexError,
    search::{column::Test, query::Range},
    semver::Version,
};

/// Documents with the version `value` in the field at `path`, scored as Lucene scores a word.
pub(super) fn term(ctx: &Context<'_>, path: &str, value: &Value, boost: f32) -> Compiled {
    if ctx.mappings.is_indexed(path) {
        joined_term(ctx, path, &text(value), boost)
    } else {
        // As in OpenSearch, which looks for it among the keys.
        constant(keywords(ctx, path, std::slice::from_ref(value)), boost)
    }
}

/// What a version must be to lie in `range`.
///
/// # Errors
///
/// OpenSearch's for a bound that is no version, and for a field that no query searches.
pub(super) fn between(ctx: &Context<'_>, range: &Range) -> Result<Test, IndexError> {
    let path = &range.field;
    let found = bounds(range, |value, _| Version::parse(&text(value)));
    match found {
        Ok((lower, upper)) if access::is_kept(ctx.mappings, path) => {
            let key = |bound: Bound<Version>| bound.map(|version| version.key());
            Ok(Test::Text(key(lower), key(upper)))
        }
        _ => {
            let [lower, upper] = [
                range.gt.as_ref().or(range.gte.as_ref()),
                range.lt.as_ref().or(range.lte.as_ref()),
            ]
            .map(shown);
            Err(shard_error(
                ctx,
                format!(
                    "Failed to create range query for field [{path}]. Lower term: [{lower}], Upper term: [{upper}]"
                ),
            ))
        }
    }
}

/// `bound` as Java shows it: a text as its bytes.
fn shown(bound: Option<&Value>) -> String {
    match bound {
        None => "null".to_owned(),
        Some(Value::String(text)) => {
            let bytes: Vec<String> = text.bytes().map(|byte| format!("{byte:x}")).collect();
            format!("[{}]", bytes.join(" "))
        }
        Some(other) => text(other),
    }
}
