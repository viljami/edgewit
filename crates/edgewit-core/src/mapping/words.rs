//! How the words of a field are indexed and weighed (ADR 0209): `index_options`, `norms`, `term_vector`, `similarity`,
//! `boost`, `index_phrases`, `index_prefixes`, `fielddata` and `fielddata_frequency_filter`.
//! <https://docs.opensearch.org/3.10/mappings/mapping-parameters/index/>

use serde_json::{Map, Value, json};

use super::{
    FieldType, Mappings, Options, TextField, given::flag, match_only, options, typing, wildcard,
};
use crate::{
    analysis::params, document::preview, error::IndexError, fields, java_number,
    similarity::Weighing,
};

const BOOST: &str = "boost";
const FIELDDATA: &str = "fielddata";
const FILTER: &str = "fielddata_frequency_filter";
const INDEX_OPTIONS: &str = "index_options";
const NORMS: &str = "norms";
const PHRASES: &str = "index_phrases";
const PREFIXES: &str = "index_prefixes";
const SIMILARITY: &str = "similarity";
const STORE: &str = "store";
const TERM_VECTOR: &str = "term_vector";

/// Those that an update takes over, so that one it does not mention is gone.
pub(super) const UPDATED: [&str; 3] = [BOOST, FIELDDATA, NORMS];

/// Ends the path of the pairs of neighbouring words of a field with `index_phrases`.
pub const PAIRS: &str = "._index_phrase";
/// Ends the path of the starts of the words of a field with `index_prefixes`.
pub const STARTS: &str = "._index_prefix";

/// The lengths of the starts that `index_prefixes` keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lengths {
    pub min: usize,
    pub max: usize,
}

/// Ends the refusal of a parameter that only `text` has.
const INSTEAD: &str = ". Use text field instead";

/// Reads `param` of the field `name` at `path`, or `None` when it is not one of these or the field's type does not have
/// it. The value is what `GET` shows, or `Null` for a default, which it does not show.
///
/// # Errors
///
/// OpenSearch's for a value it refuses, and Edgewit's `mapper_parsing_exception` for one that only OpenSearch takes.
pub(super) fn read(
    options: &Options,
    path: &str,
    (name, field): (&str, &FieldType),
    param: &str,
    value: &Value,
) -> Result<Option<Value>, IndexError> {
    let kind = wildcard::name_of(options, path, field);
    let (is_text, match_only) = match field {
        FieldType::Text(TextField { match_only, .. }) => (true, *match_only),
        _ => (false, false),
    };
    let is_keyword = kind == "keyword";
    let is_typed = matches!(field, FieldType::Text(text) if text.typed.is_some());
    if is_typed && typing::is_unknown(param) {
        return Ok(None);
    }
    if value.is_null() && has(is_text, param) {
        return Err(IndexError::mapper_parsing(format!(
            "[{param}] on mapper [{name}] of type [{kind}] must not have a [null] value"
        )));
    }
    Ok(Some(match param {
        SIMILARITY if is_text || is_keyword => similarity(value)?,
        INDEX_OPTIONS if !match_only && (is_text || is_keyword) => {
            index_options(name, is_text, value)?
        }
        NORMS if is_text || is_keyword => match flag(value)? {
            true if match_only => return Err(match_only::refused("Norms", "")),
            on if match_only || on == is_text => Value::Null,
            on => on.into(),
        },
        TERM_VECTOR if is_text => term_vector(value)?,
        PHRASES if is_text => match only_true(value)? {
            Value::Bool(_) if match_only => {
                return Err(match_only::refused("Index phrases", INSTEAD));
            }
            read => read,
        },
        PREFIXES if is_text => match prefixes(name, value)? {
            Value::Object(_) if match_only => {
                return Err(match_only::refused("Index prefixes", INSTEAD));
            }
            read => read,
        },
        FIELDDATA if is_text => only_true(value)?,
        FILTER if is_text => filter(name, value)?,
        BOOST
            if (is_text && !is_typed)
                || is_keyword
                || kind == "boolean"
                || matches!(
                    field,
                    FieldType::Date(_) | FieldType::DateNanos(_) | FieldType::Range(_)
                ) =>
        {
            boost(name, value)?
        }
        // OpenSearch warns that they have no effect, and forgets them.
        BOOST | SIMILARITY | INDEX_OPTIONS if !match_only => Value::Null,
        _ => return Ok(None),
    }))
}

/// Whether a `text` field has `param`, and refuses `null` for it.
fn has(is_text: bool, param: &str) -> bool {
    is_text && [TERM_VECTOR, FIELDDATA, FILTER, PHRASES].contains(&param)
}

/// Those of `options` that the hidden fields of a `search_as_you_type` field have from it.
pub(super) fn kept_by_parts(options: &Map<String, Value>) -> Map<String, Value> {
    let kept = |param: &str| ["index", INDEX_OPTIONS, NORMS, SIMILARITY].contains(&param);
    let options = options.iter().filter(|(param, _)| kept(param));
    options
        .map(|(param, value)| (param.clone(), value.clone()))
        .collect()
}

fn only_true(value: &Value) -> Result<Value, IndexError> {
    Ok(if flag(value)? {
        true.into()
    } else {
        Value::Null
    })
}

fn unsupported(param: &str, given: &str, name: &str) -> IndexError {
    IndexError::mapper_parsing(format!(
        "[{param}] of [{given}] on field [{name}] is not supported by Edgewit"
    ))
}

fn similarity(value: &Value) -> Result<Value, IndexError> {
    let given = params::text(value);
    match given.as_str() {
        _ if value.is_null() => Ok(Value::Null),
        "classic" => Err(IndexError::illegal_argument(
            "The [classic] similarity may not be used anymore. Please use the [BM25] similarity or build a custom \
             [scripted] similarity instead.",
        )),
        // The index has it if its settings define it: see `check_similarities`.
        _ => Ok(given.into()),
    }
}

/// `value`, which is one of `accepted`, or `Null` for the first of them, the default.
fn one_of(param: &str, value: &Value, accepted: &[&str]) -> Result<Value, IndexError> {
    let given = params::text(value);
    match accepted.iter().position(|accepted| *accepted == given) {
        Some(0) => Ok(Value::Null),
        Some(_) => Ok(given.into()),
        None => Err(IndexError::mapper_parsing(format!(
            "Unknown value [{given}] for field [{param}] - accepted values are [{}]",
            accepted.join(", ")
        ))),
    }
}

/// What the index keeps of a word. `offsets` makes highlighting faster in OpenSearch, and changes nothing here.
fn index_options(name: &str, is_text: bool, value: &Value) -> Result<Value, IndexError> {
    if is_text {
        let accepted = ["positions", "docs", "freqs", "offsets"];
        return one_of(INDEX_OPTIONS, value, &accepted);
    }
    match one_of(INDEX_OPTIONS, value, &["docs", "freqs"])? {
        Value::Null => Ok(Value::Null),
        _ => Err(unsupported(INDEX_OPTIONS, "freqs", name)),
    }
}

/// What OpenSearch keeps of each document's words, to highlight long texts faster. It changes nothing here.
fn term_vector(value: &Value) -> Result<Value, IndexError> {
    let accepted = [
        "no",
        "yes",
        "with_positions",
        "with_offsets",
        "with_positions_offsets",
        "with_positions_payloads",
        "with_positions_offsets_payloads",
    ];
    one_of(TERM_VECTOR, value, &accepted)
}

/// The parameters in `value`, which has none but `known`.
fn object<'v>(
    name: &str,
    param: &str,
    value: &'v Value,
    known: &[&str],
) -> Result<&'v Map<String, Value>, IndexError> {
    let Value::Object(given) = value else {
        return Err(IndexError::mapper_parsing(format!(
            "[{param}] on field [{name}] must be an object, got [{}]",
            preview(value)
        )));
    };
    if given.keys().any(|given| !known.contains(&given.as_str())) {
        return Err(options::unsupported(name, given, known));
    }
    Ok(given)
}

/// A whole number, as OpenSearch reads one from a number or a text.
pub(super) fn whole(value: Option<&Value>, default: i32) -> Result<i32, IndexError> {
    match value {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Number(number)) if number.is_f64() => {
            let why = format!("{number} is not an integer value");
            Err(IndexError::illegal_argument(why))
        }
        Some(value) => {
            let text = params::text(value);
            text.parse().map_err(|_| IndexError::number_format(&text))
        }
    }
}

fn prefixes(name: &str, value: &Value) -> Result<Value, IndexError> {
    if value.is_null() {
        return Ok(Value::Null);
    }
    let given = object(name, PREFIXES, value, &["min_chars", "max_chars"])?;
    let min = whole(given.get("min_chars"), 2)?;
    let max = whole(given.get("max_chars"), 5)?;
    let refused = if min > max {
        format!("min_chars [{min}] must be less than max_chars [{max}]")
    } else if min < 1 {
        format!("min_chars [{min}] must be greater than zero")
    } else if max >= 20 {
        format!("max_chars [{max}] must be less than 20")
    } else {
        return Ok(json!({ "min_chars": min, "max_chars": max }));
    };
    Err(IndexError::illegal_argument(refused))
}

/// Which words sorts and aggregations of a field with `fielddata` leave out, by how many documents of a segment hold
/// them. Edgewit leaves none out, and refuses one that would.
fn filter(name: &str, value: &Value) -> Result<Value, IndexError> {
    let given = object(name, FILTER, value, &["min", "max", "min_segment_size"])?;
    let number = |param: &str, default: f64| -> Result<f64, IndexError> {
        match given.get(param) {
            None | Some(Value::Null) => Ok(default),
            Some(value) => {
                let text = params::text(value);
                java_number::parse_double(&text).ok_or_else(|| IndexError::number_format(&text))
            }
        }
    };
    let (min, max) = (number("min", 0.0)?, number("max", MOST)?);
    let size = whole(given.get("min_segment_size"), 0)?;
    let filter = json!({ "min": min, "max": max, "min_segment_size": size });
    let default = json!({ "min": 0.0, "max": MOST, "min_segment_size": 0 });
    if filter == default {
        Ok(Value::Null)
    } else {
        Err(unsupported(FILTER, &params::text(value), name))
    }
}

/// Java's largest `int`, the `max` of a filter without one.
const MOST: f64 = 2_147_483_647.0;

/// The weight of a whole value or word of the field in a query.
fn boost(name: &str, value: &Value) -> Result<Value, IndexError> {
    let given = params::text(value);
    match java_number::parse_float(&given) {
        Some(1.0) => Ok(Value::Null),
        // Its shortest text, so that `GET` shows 1.1 and not the `f64` closest to it.
        Some(boost) if boost.is_finite() => Ok(boost
            .to_string()
            .parse::<f64>()
            .map_or(Value::Null, Value::from)),
        Some(_) => Err(unsupported(BOOST, &given, name)),
        None => Err(IndexError::number_format(&given)),
    }
}

/// Refuses parameters of the text field `name` that need others, given its `options`.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception`.
pub(super) fn check(
    field: &TextField,
    name: &str,
    options: Option<&Map<String, Value>>,
) -> Result<(), IndexError> {
    let given = |param: &str| options.and_then(|options| options.get(param));
    let is_indexed = given("index") != Some(&Value::Bool(false));
    let has_positions = is_indexed && has_positions(options);
    let why = if field.position_increment_gap.is_some() && !has_positions {
        format!("Cannot set position_increment_gap on field [{name}] without positions enabled")
    } else if given(FIELDDATA).is_some() && !is_indexed {
        format!("Cannot enable fielddata on a [text] field that is not indexed: [{name}]")
    } else if given(PREFIXES).is_some() && !is_indexed {
        format!("Cannot set index_prefixes on unindexed field [{name}]")
    } else if given(PHRASES).is_some() && !is_indexed {
        format!("Cannot set index_phrases on unindexed field [{name}]")
    } else if given(PHRASES).is_some() && !has_positions {
        format!("Cannot set index_phrases on field [{name}] if positions are not enabled")
    } else {
        return Ok(());
    };
    Err(IndexError::illegal_argument(why))
}

fn has_positions(options: Option<&Map<String, Value>>) -> bool {
    let kept = options.and_then(|options| options.get(INDEX_OPTIONS));
    !matches!(kept.and_then(Value::as_str), Some("docs" | "freqs"))
}

/// The parameters that `field` keeps, with their values `from` before and `to` after an update, as OpenSearch shows
/// them when they would change. The names of the analyzers of a `text` field are `analyzers`.
pub(super) fn fixed(
    field: &FieldType,
    [from, to]: [Option<&Map<String, Value>>; 2],
    own: [Vec<(&'static str, String)>; 2],
) -> Vec<(&'static str, String, String)> {
    let is_text = matches!(field, FieldType::Text(_));
    let match_only = matches!(field, FieldType::Text(text) if text.match_only);
    let compared = |param: &'static str, default: &str| {
        let [from, to] = [from, to].map(|options| shown(options, param, default));
        (param, from, to)
    };
    let mut out = vec![compared(STORE, "false")];
    if !is_text && !matches!(field, FieldType::Keyword) {
        return out;
    }
    if !match_only {
        out.push(compared(
            INDEX_OPTIONS,
            if is_text { "positions" } else { "docs" },
        ));
        // They may be turned off.
        let default = if is_text { "true" } else { "false" };
        if shown(from, NORMS, default) == "false" {
            out.push(compared(NORMS, default));
        }
    }
    if is_text {
        out.push(compared(TERM_VECTOR, "no"));
    }
    let [from, to] = own;
    let mut own = from
        .into_iter()
        .zip(to)
        .map(|((param, from), (_, to))| (param, from, to));
    out.extend(own.next());
    out.push(compared(SIMILARITY, "null"));
    out.extend(own);
    let is_typed = matches!(field, FieldType::Text(text) if text.typed.is_some());
    if is_text && !match_only && !is_typed {
        out.push(compared(PHRASES, "false"));
        out.push(compared(PREFIXES, "null"));
    }
    out
}

fn shown(options: Option<&Map<String, Value>>, param: &str, default: &str) -> String {
    match options.and_then(|options| options.get(param)) {
        None => default.to_owned(),
        Some(Value::Object(prefixes)) => format!(
            "{{ min_chars={}, max_chars={} }}",
            prefixes["min_chars"], prefixes["max_chars"]
        ),
        Some(value) => params::text(value),
    }
}

impl Mappings {
    fn param(&self, path: &str, param: &str) -> Option<&Value> {
        self.options.get(path)?.get(param)
    }

    /// Whether the index has the places of the words of the `text` field at `path`.
    #[must_use]
    pub fn has_positions(&self, path: &str) -> bool {
        fields::is_match_only(self, path) || has_positions(self.options.get(path))
    }

    /// Whether the index has each word of a document of the `text` field at `path` once: `index_options: docs`.
    #[must_use]
    pub fn keeps_words_once(&self, path: &str) -> bool {
        self.param(path, INDEX_OPTIONS).and_then(Value::as_str) == Some("docs")
    }

    /// Whether the index has the length of each value of the `text` field at `path`.
    #[must_use]
    pub fn has_norms(&self, path: &str) -> bool {
        self.param(path, NORMS) != Some(&Value::Bool(false))
    }

    /// Whether OpenSearch keeps where each word of the `text` field at `path` stands in the text: it then highlights
    /// without splitting the text again.
    #[must_use]
    pub fn keeps_offsets(&self, path: &str) -> bool {
        self.param(path, INDEX_OPTIONS).and_then(Value::as_str) == Some("offsets")
            || self.keeps_vectors(path)
    }

    /// Whether OpenSearch keeps the words of each document of the `text` field at `path`, and where they stand in it.
    #[must_use]
    pub fn keeps_vectors(&self, path: &str) -> bool {
        self.term_vector(path)
            .is_some_and(|kept| kept.contains("offsets"))
    }

    /// What `term_vector` keeps of each word of the `text` field at `path`; `None` when it keeps nothing.
    #[must_use]
    pub fn term_vector(&self, path: &str) -> Option<&str> {
        self.param(path, TERM_VECTOR)?.as_str()
    }

    /// Whether the index has the pairs of neighbouring words of the `text` field at `path`, under its path and [`PAIRS`].
    #[must_use]
    pub fn keeps_pairs(&self, path: &str) -> bool {
        self.param(path, PHRASES).is_some()
    }

    /// The lengths of the starts of words that the index has of the `text` field at `path`, under its path and [`STARTS`].
    #[must_use]
    pub fn keeps_starts(&self, path: &str) -> Option<Lengths> {
        let given = self.param(path, PREFIXES)?;
        let length = |name: &str| usize::try_from(given.get(name)?.as_u64()?).ok();
        Some(Lengths {
            min: length("min_chars")?,
            max: length("max_chars")?,
        })
    }

    /// Whether the `text` field at `path` can be sorted by and aggregated on.
    #[must_use]
    pub fn has_fielddata(&self, path: &str) -> bool {
        self.param(path, FIELDDATA).is_some()
    }

    /// What a query for a whole value or word of the field at `path` multiplies its score by.
    #[must_use]
    pub fn boost(&self, path: &str) -> f32 {
        self.param(path, BOOST)
            .and_then(|boost| java_number::parse_float(&boost.to_string()))
            .unwrap_or(1.0)
    }

    /// How the words of the field at `path`, or their pairs or starts, are weighed.
    #[must_use]
    pub fn weighing(&self, path: &str) -> Weighing {
        let starts = path.strip_suffix(STARTS);
        let field = starts.or_else(|| path.strip_suffix(PAIRS)).unwrap_or(path);
        let named = self.param(field, SIMILARITY).and_then(Value::as_str);
        let similarity = self.similarities.get(named).unwrap_or_default();
        similarity.weighing(starts.is_none() && self.has_norms(field))
    }

    /// Checks that the index has the similarities that `options` name.
    ///
    /// # Errors
    ///
    /// OpenSearch's `mapper_parsing_exception` for one that it has not.
    pub(super) fn check_similarities(&self, options: &Options) -> Result<(), IndexError> {
        options.iter().try_for_each(|(path, given)| {
            let Some(named) = given.get(SIMILARITY).and_then(Value::as_str) else {
                return Ok(());
            };
            let field = path.rsplit('.').next().unwrap_or(path);
            self.similarities.check(field, named)
        })
    }
}

#[cfg(test)]
mod tests;
