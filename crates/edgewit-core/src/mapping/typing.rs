//! `search_as_you_type` (ADR 0234): a `text` field with hidden fields below it, which hold the runs of 2 to 4 words side by
//! side of its value (`._2gram`, `._3gram`, `._4gram`), and how the longest of these runs start (`._index_prefix`).
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/search-as-you-type/>

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::{FieldType, Mappings, Options, TextField, given, options, words};
use crate::{
    analysis::{Analyzer, kept::Kept},
    error::IndexError,
    fields,
};

pub(super) const TYPE: &str = "search_as_you_type";
const DOC_VALUES: &str = "doc_values";
const SIZE: &str = "max_shingle_size";
const SIZES: std::ops::RangeInclusive<i32> = 2..=4;
/// Parameters of `text` that the type does not have.
const NONE_OF: [&str; 7] = [
    "eager_global_ordinals",
    "fielddata",
    "fielddata_frequency_filter",
    "ignore_above",
    "index_phrases",
    "index_prefixes",
    "position_increment_gap",
];

/// Which part of a `search_as_you_type` field a `text` field is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Typed {
    /// The field itself, with runs of up to so many words below it.
    Whole(u8),
    /// Its runs of so many words.
    Runs(u8),
    /// The starts of its runs of so many words.
    Starts(u8),
}

impl Typed {
    /// As a new field has it.
    pub(super) const DEFAULT: Self = Self::Whole(3);

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Whole(_) | Self::Runs(_) => TYPE,
            Self::Starts(_) => "prefix",
        }
    }

    /// Whether the mapping shows no such field: it follows from the one above it.
    #[must_use]
    pub fn is_hidden(self) -> bool {
        !matches!(self, Self::Whole(_))
    }

    /// `[index, search]`, the analyzers of the whole field, as this part has them.
    pub(super) fn analyzers(self, [index, search]: [Analyzer; 2]) -> [Analyzer; 2] {
        let (kept, sought) = match self {
            Self::Whole(_) => return [index, search],
            Self::Runs(size) => (Kept::Shingles(size.into()), size),
            Self::Starts(size) => (Kept::ShingleStarts(size.into()), size),
        };
        let sought = Kept::Shingles(sought.into());
        [index.keeping(kept, false), search.keeping(sought, false)]
    }
}

/// Reads one of the parameters of the type; `false` for one that it reads as `text` does.
///
/// # Errors
///
/// OpenSearch's for a value that it refuses, and for a parameter of `text` that this type does not have.
pub(super) fn set(
    typed: &mut Typed,
    (name, param): (&str, &str),
    value: &Value,
) -> Result<bool, IndexError> {
    if value.is_null() && [SIZE, DOC_VALUES].contains(&param) {
        return Err(given::null(param, name, TYPE));
    }
    match param {
        SIZE => {
            let size = words::whole(Some(value), 0)?;
            let Some(size) = SIZES
                .contains(&size)
                .then(|| u8::try_from(size).ok())
                .flatten()
            else {
                return Err(IndexError::mapper_parsing(format!(
                    "[{SIZE}] must be at least [{}] and at most [{}], got [{size}]",
                    SIZES.start(),
                    SIZES.end()
                )));
            };
            *typed = Typed::Whole(size);
        }
        DOC_VALUES if given::flag(value)? => {
            return Err(IndexError::mapper_parsing(format!(
                "Cannot set [{DOC_VALUES}] on field of type [{TYPE}]"
            )));
        }
        DOC_VALUES => {}
        "index" if given::flag(value)? => {}
        "store" if !given::flag(value)? => {}
        _ if is_unknown(param) => return Err(options::unknown(param, name, TYPE)),
        _ => return Ok(false),
    }
    Ok(true)
}

/// Whether `text` has `param`, and this type does not.
pub(super) fn is_unknown(param: &str) -> bool {
    NONE_OF.contains(&param)
}

/// Gives the `field` at `path` the hidden fields below it, when it is of this type.
///
/// # Errors
///
/// OpenSearch's `mapper_parsing_exception` for a multi-field with the name of one.
pub(super) fn settle(
    field: &mut FieldType,
    path: &str,
    options: &mut Options,
) -> Result<(), IndexError> {
    let FieldType::Text(text) = field else {
        return Ok(());
    };
    let Some(Typed::Whole(size)) = text.typed else {
        return Ok(());
    };
    let runs = (2..=size).map(|size| (runs_of(size), Typed::Runs(size)));
    let starts = (words::STARTS[1..].to_owned(), Typed::Starts(size));
    let given = options.get(path).map(words::kept_by_parts);
    for (name, typed) in runs.chain([starts]) {
        let path = format!("{path}.{name}");
        let part = text.part(typed);
        if text.fields.insert(name, FieldType::Text(part)).is_some() {
            return Err(IndexError::mapper_parsing(format!(
                "Field [{path}] is defined more than once"
            )));
        }
        if let Some(given) = given.as_ref().filter(|given| !given.is_empty()) {
            options.insert(path, given.clone());
        }
    }
    Ok(())
}

fn runs_of(size: u8) -> String {
    format!("_{size}gram")
}

/// What `GET /{index}/_mapping` adds for `typed` to what it shows of a `text` field.
pub(super) fn render(typed: Typed, shown: &mut Map<String, Value>) {
    shown.insert(DOC_VALUES.to_owned(), false.into());
    if let Typed::Whole(size) = typed {
        shown.insert(SIZE.to_owned(), size.into());
    }
}

/// The hidden fields below a field that the mapping shows as `definition`, each with what `GET /{index}/_mapping/field`
/// shows of it.
pub(super) fn shown_parts(definition: &Value) -> Vec<(String, Value)> {
    let size = definition[SIZE]
        .as_u64()
        .and_then(|size| u8::try_from(size).ok());
    let Some(size) = size.filter(|_| definition["type"] == TYPE) else {
        return Vec::new();
    };
    let shown = |name: String, kind: &str| (name, json!({"type": kind, DOC_VALUES: false}));
    let mut parts: Vec<_> = (2..=size)
        .map(|size| shown(runs_of(size), "shingle"))
        .collect();
    parts.push(shown(words::STARTS[1..].to_owned(), "prefix"));
    parts
}

/// The parameter that says how long runs get, as OpenSearch shows it when it would change.
pub(super) fn fixed(typed: Typed) -> Option<(&'static str, String)> {
    match typed {
        Typed::Whole(size) => Some((SIZE, size.to_string())),
        _ => None,
    }
}

/// Where the index has what a query on a part of a `search_as_you_type` field looks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parts {
    /// Which part the query is on.
    pub on: Typed,
    /// The most words of a run.
    longest: u8,
    /// The path of the whole field.
    whole: String,
}

impl Parts {
    /// The path of the whole field.
    #[must_use]
    pub fn whole(&self) -> &str {
        &self.whole
    }

    /// The path of the starts of runs.
    #[must_use]
    pub fn starts(&self) -> String {
        format!("{}{}", self.whole, words::STARTS)
    }

    /// The path of the runs that a phrase of so many words is made of, and how many words each has.
    #[must_use]
    pub fn runs(&self, words: usize) -> (String, usize) {
        let size = u8::try_from(words).map_or(self.longest, |words| words.clamp(2, self.longest));
        (format!("{}.{}", self.whole, runs_of(size)), size.into())
    }

    /// Whether the index has every text of the length of `start` that a run starts with.
    #[must_use]
    pub fn has_start(&self, start: &str) -> bool {
        start.encode_utf16().count() <= crate::analysis::kept::LONGEST
    }
}

impl Mappings {
    /// The parts of the `search_as_you_type` field that the field at `path` is one of; `None` for another field.
    #[must_use]
    pub fn typed_parts(&self, path: &str) -> Option<Parts> {
        let part = |path: &str| match fields::lookup(self, path) {
            Some(FieldType::Text(text)) => text.typed,
            _ => None,
        };
        let on = part(path)?;
        let path = self.target(path);
        let whole = match path.rsplit_once('.') {
            Some((whole, _)) if on.is_hidden() => whole,
            _ => &path,
        };
        let Some(Typed::Whole(longest)) = part(whole) else {
            return None;
        };
        Some(Parts {
            on,
            longest,
            whole: whole.to_owned(),
        })
    }

    /// Whether the field at `path` has the starts of runs, which has no phrases.
    #[must_use]
    pub fn is_starts(&self, path: &str) -> bool {
        let parts = self.typed_parts(path);
        parts.is_some_and(|parts| matches!(parts.on, Typed::Starts(_)))
    }
}

/// Whether a value of the field at `path` cannot be kept: it is neither indexed nor stored.
#[must_use]
pub(crate) fn keeps_nothing(mappings: &Mappings, path: &str, text: &TextField) -> bool {
    let options = mappings.options.get(path);
    let is_stored = options.and_then(|options| options.get("store")) == Some(&Value::Bool(true));
    text.typed.is_some() && !is_stored && super::access::is_off(options, "index")
}

#[cfg(test)]
mod tests;
