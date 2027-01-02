//! `common` as a request gives it.

use super::{CommonTerms, Wanted};
use crate::{
    error::IndexError,
    json_tree::{Field, Kind, Node},
    search::{
        full_text::{self, Operator},
        given, params,
        query::{self, Query},
    },
};

pub const NAME: &str = "common";

/// Parses `{"common": {"body": {"query": "the quick fox", "cutoff_frequency": 0.001}}}`, or `{"common": {"body": "the quick
/// fox"}}`.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for a second field or an unknown parameter, and `illegal_argument_exception` without a
/// field or a text.
pub fn parse(body: &Node) -> Result<Query, IndexError> {
    let field = full_text::one_field(NAME, body)?;
    if field.name.is_empty() {
        return Err(IndexError::illegal_argument("field name is null or empty"));
    }
    let either = || Wanted {
        operator: Operator::Or,
        minimum_should_match: None,
    };
    let mut text = None;
    let mut parsed = CommonTerms {
        field: field.name.clone(),
        text: String::new(),
        analyzer: None,
        cutoff: 0.01,
        rare: either(),
        common: either(),
        boost: 1.0,
    };
    match &field.value.kind {
        Kind::Object(params) => {
            for param in params {
                take(&mut parsed, &mut text, &param.name, &param.value)?;
            }
        }
        Kind::Null => {}
        _ => text = Some(params::text(&field.value)?),
    }
    parsed.text = text.ok_or_else(|| IndexError::illegal_argument("text cannot be null"))?;
    Ok(Query::CommonTerms(Box::new(parsed)))
}

/// One parameter. OpenSearch passes over a `null`, and reads each item of a list as if it stood by itself.
fn take(
    query: &mut CommonTerms,
    text: &mut Option<String>,
    name: &str,
    value: &Node,
) -> Result<(), IndexError> {
    match &value.kind {
        Kind::Null => return Ok(()),
        Kind::Array(items) => {
            return items
                .iter()
                .try_for_each(|item| take(query, text, name, item));
        }
        Kind::Object(params) if name == "minimum_should_match" => {
            return params.iter().try_for_each(|param| minimum(query, param));
        }
        Kind::Object(_) => return Err(unsupported(name, value)),
        _ => {}
    }
    match name {
        "query" => *text = Some(value.as_text()),
        "analyzer" => query.analyzer = Some(value.as_text()),
        "disable_coord" | "_name" => {}
        "boost" => query.boost = query::boost(NAME, value)?,
        "high_freq_operator" => query.common.operator = full_text::operator(value)?,
        "low_freq_operator" => query.rare.operator = full_text::operator(value)?,
        "minimum_should_match" => query.rare.minimum_should_match = Some(value.as_text()),
        "cutoff_frequency" => query.cutoff = given::float(value)?,
        _ => return Err(unsupported(name, value)),
    }
    Ok(())
}

/// `low_freq` or `high_freq` of `minimum_should_match`.
fn minimum(query: &mut CommonTerms, param: &Field) -> Result<(), IndexError> {
    let Field { name, value, .. } = param;
    if let Kind::Null | Kind::Array(_) | Kind::Object(_) = value.kind {
        let token = value.token();
        let why = format!("[{NAME}] unexpected token type [{token}] after [{name}]");
        return Err(IndexError::parsing(why, value.pos));
    }
    let wanted = match name.as_str() {
        "low_freq" => &mut query.rare,
        "high_freq" => &mut query.common,
        _ => {
            let why =
                format!("[{NAME}] query does not support [{name}] for [minimum_should_match]");
            return Err(IndexError::parsing(why, value.pos));
        }
    };
    wanted.minimum_should_match = Some(value.as_text());
    Ok(())
}

fn unsupported(name: &str, value: &Node) -> IndexError {
    let why = format!("[{NAME}] query does not support [{name}]");
    IndexError::parsing(why, value.pos)
}
