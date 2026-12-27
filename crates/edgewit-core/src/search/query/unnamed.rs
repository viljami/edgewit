//! A query of a field without a name, as in `{"term": {"": "x"}}`, which would find nothing.

use crate::{error::IndexError, json_tree::Field};

/// OpenSearch's error for the query `clause`, when its field has no name and the query needs one. OpenSearch looks once it
/// has read the whole query.
pub(super) fn refused(clause: &Field) -> Option<IndexError> {
    let why = match clause.name.as_str() {
        "term" | "range" | "prefix" | "wildcard" | "regexp" | "span_term" => {
            "field name is null or empty".to_owned()
        }
        "fuzzy" => "field name cannot be null or empty".to_owned(),
        "terms" => "field name cannot be null.".to_owned(),
        name @ ("match_phrase" | "match_bool_prefix") => format!("[{name}] requires fieldName"),
        _ => return None,
    };
    let fields = clause.value.fields().unwrap_or_default();
    let is_unnamed = fields.iter().any(|field| field.name.is_empty());
    is_unnamed.then(|| IndexError::illegal_argument(why))
}
