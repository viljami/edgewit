//! Queries on the metadata fields that no mapping has: `_id`, `_index` and `_seq_no`, with OpenSearch's errors for what
//! they cannot be asked for, and for `_version` and `_source`.
//! <https://docs.opensearch.org/3.10/field-types/metadata-fields/index/>

use std::collections::BTreeMap;

use serde_json::Value;

use super::{
    compile::text,
    multi_match, now,
    query::{Bool, Query, Range},
    term_pattern::{Kind, TermPattern},
};
use crate::{
    alias::Alias,
    catalog::{IndexMeta, glob_matches},
    error::{ErrorKind, IndexError},
    fields::{ID, INDEX, SEQ_NO, SOURCE, VERSION},
    ingest::index_name,
    settings::IndexSettings,
};

/// The fields that this module answers for.
pub const FIELDS: [&str; 5] = [ID, INDEX, SEQ_NO, VERSION, SOURCE];

/// The names a query finds an index by.
#[derive(Debug, Clone, Copy)]
pub struct Names<'a> {
    pub index: &'a str,
    aliases: &'a BTreeMap<String, Alias>,
    /// The data stream it is an index of.
    stream: Option<&'a str>,
    settings: &'a IndexSettings,
    /// The index itself, for what its scripts read.
    pub meta: &'a IndexMeta,
    /// Whether queries are rewritten to be marked in the hits ([`Names::to_mark`]).
    is_to_mark: bool,
}

impl<'a> Names<'a> {
    #[must_use]
    pub fn of(meta: &'a IndexMeta) -> Self {
        Self {
            index: &meta.name,
            aliases: &meta.aliases,
            stream: meta.data_stream.as_ref().map(|of| of.stream.as_str()),
            settings: &meta.settings,
            meta,
            is_to_mark: false,
        }
    }

    /// For a query whose words are marked in the hits: those on the metadata fields stay as they are.
    #[must_use]
    pub const fn to_mark(self) -> Self {
        Self {
            is_to_mark: true,
            ..self
        }
    }

    /// The fields to search for a query that names none; `None` for every field.
    #[must_use]
    pub fn default_fields(self) -> Option<Vec<(String, f32)>> {
        let fields = self.settings.default_fields()?;
        if fields.is_empty() {
            // No field has this name, so nothing is found.
            return Some(vec![(String::new(), 1.0)]);
        }
        let parsed = multi_match::weighted("query_string", fields.clone());
        Some(parsed.unwrap_or_else(|_| fields.into_iter().map(|field| (field, 1.0)).collect()))
    }

    /// Whether `pattern`, in which `*` is any text, is one of them.
    fn have(self, pattern: &str) -> Result<bool, String> {
        if pattern.is_empty() {
            return Err("no such index []".to_owned());
        }
        let dated;
        let mut pattern = pattern;
        if pattern.starts_with('<') {
            dated = index_name::resolve(pattern, now()).map_err(|error| error.reason)?;
            pattern = &dated;
        }
        let mut names = self.aliases.keys().map(String::as_str).chain(self.stream);
        Ok(glob_matches(pattern, self.index) || names.any(|name| glob_matches(pattern, name)))
    }
}

/// What a query asks of a field.
enum Asked<'q> {
    /// One of the values, given by a term or as the text of a full-text query.
    Values(&'q [Value], IsText),
    Range(&'q Range),
    Pattern(&'q TermPattern),
    Fuzzy,
    PhrasePrefix,
    Exists,
}

#[derive(PartialEq, Eq)]
enum IsText {
    Yes,
    No,
}

/// What `query` asks of which field, with its boost and whether it is lenient; `None` for a query of another kind.
fn asked(query: &Query) -> Option<(&str, Asked<'_>, f32, bool)> {
    Some(match query {
        Query::Term {
            field,
            value,
            boost,
        } => {
            let values = Asked::Values(std::slice::from_ref(value), IsText::No);
            (field, values, *boost, false)
        }
        Query::Terms {
            field,
            values,
            boost,
        } => (field, Asked::Values(values, IsText::No), *boost, false),
        Query::Match(query) => {
            let asked = match query.fuzzy {
                Some(_) => Asked::Fuzzy,
                None => Asked::Values(std::slice::from_ref(&query.query), IsText::Yes),
            };
            (&query.field, asked, query.boost, query.lenient)
        }
        Query::MatchPhrase(query) => {
            let values = Asked::Values(std::slice::from_ref(&query.query), IsText::Yes);
            (&query.field, values, query.boost, query.lenient)
        }
        Query::PhrasePrefix(query) => {
            let asked = Asked::PhrasePrefix;
            (&query.field, asked, query.boost, query.lenient)
        }
        Query::Range(range) => (&range.field, Asked::Range(range), range.boost, false),
        Query::TermPattern(query) => (&query.field, Asked::Pattern(query), query.boost, false),
        Query::Fuzzy(query) => {
            let (field, weight) = query.fields.iter().find(|(field, _)| is_known(field))?;
            (field, Asked::Fuzzy, query.boost * weight, query.lenient)
        }
        // The others are in every document, or not known.
        Query::Exists { field, boost } if field == SOURCE => (field, Asked::Exists, *boost, false),
        _ => return None,
    })
}

/// Whether `field` is one that this module answers for.
fn is_known(field: &str) -> bool {
    FIELDS.contains(&field)
}

/// The query that `query`, on a metadata field, is on the index of `names`; `None` for any other query, which stays as
/// it is.
///
/// # Errors
///
/// OpenSearch's reason why the field cannot be asked for that.
pub fn rewritten(names: Names<'_>, query: &Query) -> Result<Option<Query>, IndexError> {
    let Some((field, asked, boost, is_lenient)) = asked(query) else {
        return Ok(None);
    };
    if names.is_to_mark || !is_known(field) {
        return Ok(None);
    }
    match answer(names, field, &asked, boost) {
        Err(_) if is_lenient => Ok(Some(Query::MatchNone)),
        answered => answered,
    }
}

fn answer(
    names: Names<'_>,
    field: &str,
    asked: &Asked<'_>,
    boost: f32,
) -> Result<Option<Query>, IndexError> {
    let failed = |why: String| Err(IndexError::illegal_argument(why));
    let unasked = |why: String| Err(IndexError::of(ErrorKind::QueryShardException, why));
    let only_on = |kind: &str, fields: &str| {
        format!(
            "Can only use {kind} queries on {fields} fields - not on [{field}] which is of type [{field}]"
        )
    };
    let when = |found: bool| {
        Some(if found {
            Query::MatchAll { boost }
        } else {
            Query::MatchNone
        })
    };
    let one_of = |patterns: &mut dyn Iterator<Item = String>| {
        for pattern in patterns {
            match names.have(&pattern) {
                Ok(false) => {}
                Ok(true) => return Ok(when(true)),
                Err(why) => return failed(why),
            }
        }
        Ok(when(false))
    };
    match (field, asked) {
        (_, Asked::Values([], _)) => Ok(Some(Query::MatchNone)),
        (ID, Asked::Values(values, _)) => {
            let values: Vec<String> = values.iter().map(text).collect();
            if values.iter().any(String::is_empty) {
                return failed("Ids can't be empty".to_owned());
            }
            Ok(Some(Query::Ids { values, boost }))
        }
        (INDEX, Asked::Values(values, _)) => one_of(&mut values.iter().map(text)),
        (INDEX, Asked::Pattern(query)) if !matches!(query.kind, Kind::Regexp(_)) => {
            let mut pattern = query.value.clone();
            if query.case_insensitive {
                pattern.make_ascii_lowercase();
            }
            if query.kind == Kind::Prefix {
                pattern.push('*');
            }
            one_of(&mut std::iter::once(pattern))
        }
        // OpenSearch compares the text with ids as they are coded, which none is equal to.
        (ID, Asked::Pattern(query)) if query.kind == Kind::Term => Ok(Some(Query::MatchNone)),
        (SEQ_NO, Asked::Values(values, is_text)) => {
            let numbers = values.iter().map(|value| whole(value, is_text));
            match numbers.collect::<Result<Vec<i64>, _>>() {
                Ok(numbers) => Ok(Some(any_of(&numbers, boost))),
                Err(why) => Err(why),
            }
        }
        (SEQ_NO, Asked::Range(range)) => match between(range) {
            Ok(range) => Ok(range.map(Query::Range)),
            Err(why) => Err(why),
        },
        (_, Asked::Values(..) | Asked::Exists) => {
            unasked(format!("The {field} field is not searchable"))
        }
        (_, Asked::Range(_)) => failed(format!(
            "Field [{field}] of type [{field}] does not support range queries"
        )),
        (_, Asked::Pattern(query)) if query.kind == Kind::Term => unasked(format!(
            "[{field}] field which is of type [{field}], does not support case insensitive term queries"
        )),
        (_, Asked::Pattern(query)) => unasked(only_on(query.kind.name(), "keyword and text")),
        (_, Asked::Fuzzy) => failed(only_on("fuzzy", "keyword and text")),
        (_, Asked::PhrasePrefix) => failed(only_on("phrase prefix", "text")),
    }
}

/// The documents with one of the sequence numbers `numbers`.
fn any_of(numbers: &[i64], boost: f32) -> Query {
    let is = |number: &i64, boost: f32| {
        Query::Range(Range {
            field: SEQ_NO.to_owned(),
            gte: Some((*number).into()),
            lte: Some((*number).into()),
            boost,
            ..Range::default()
        })
    };
    if let [number] = numbers {
        return is(number, boost);
    }
    Query::ConstantScore {
        filter: Box::new(Query::Bool(Bool {
            should: numbers.iter().map(|number| is(number, 1.0)).collect(),
            boost: 1.0,
            ..Bool::default()
        })),
        boost,
    }
}

/// `range` with whole numbers for bounds, or `None` when it has no others.
fn between(range: &Range) -> Result<Option<Range>, IndexError> {
    let mut read = range.clone();
    let bounds = [&mut read.gt, &mut read.gte, &mut read.lt, &mut read.lte];
    for value in bounds.into_iter().flatten() {
        *value = whole(value, &IsText::No)?.into();
    }
    Ok((read != *range).then_some(read))
}

/// `value` as a sequence number, or OpenSearch's reason why it is none.
fn whole(value: &Value, is_text: &IsText) -> Result<i64, IndexError> {
    if let Value::Number(number) = value
        && let Some(fraction) = number.as_f64().filter(|_| number.is_f64())
        && *is_text == IsText::No
    {
        let written = crate::aggs::render::java_double(fraction);
        if fraction.fract() != 0.0 {
            let why = format!("Value [{written}] has a decimal part");
            return Err(IndexError::illegal_argument(why));
        }
        return format!("{fraction:.0}").parse().map_err(|_| {
            IndexError::illegal_argument(format!("Value [{written}] is out of range for a long"))
        });
    }
    let text = text(value);
    crate::java_number::parse_long(&text).ok_or_else(|| IndexError::number_format(&text))
}

#[cfg(test)]
mod tests;
