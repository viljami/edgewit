//! What a saved query needs of a document, kept with the query, so that a `percolate` query tries only the saved queries that
//! may match: some word of a list, which finds the query, and every word of another, as numbers in a column, which spares
//! reading it. What a document must match besides is left to the trial.

use super::as_text;
use crate::{
    fields::{self, Indexed},
    json_tree,
    mapping::{FieldType, Mappings, Seeks},
    routing,
    search::{
        aliased,
        by_word::{self, by_word},
        combined_fields,
        compile::text,
        full_text::{Match, Operator},
        minimum::minimum_should_match,
        multi_match,
        query::{self, Bool, Query},
        query_string,
    },
};

/// Between the name of a field and its value.
const SEPARATOR: char = '\0';
/// The word of a query that any document may match. No field is without a name.
pub const ANY: &str = "\0";
/// The longest word: tantivy drops terms that are much longer.
const LONGEST: usize = 8000;
/// The most numbers to keep of one query.
const MOST: usize = 32;

/// What a document must have to match a query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Need {
    /// Nothing that a word tells.
    Unknown,
    /// One of these words.
    OneOf(Vec<String>),
}

impl Need {
    fn of(words: Vec<String>) -> Self {
        if words.is_empty() || words.iter().any(|word| word.len() > LONGEST) {
            Self::Unknown
        } else {
            Self::OneOf(words)
        }
    }

    /// The words to keep with the query.
    #[must_use]
    pub fn into_words(self) -> Vec<String> {
        match self {
            Self::Unknown => vec![ANY.to_owned()],
            Self::OneOf(mut words) => {
                words.sort_unstable();
                words.dedup();
                words
            }
        }
    }

    /// What a document that meets `self` or `other` has.
    fn or(self, other: Self) -> Self {
        match (self, other) {
            (Self::OneOf(mut words), Self::OneOf(others)) => {
                words.extend(others);
                Self::OneOf(words)
            }
            _ => Self::Unknown,
        }
    }

    /// The need that fewer documents meet, by what the words tell: fewer words, then longer ones.
    fn stricter(self, other: Self) -> Self {
        let rank = |need: &Self| match need {
            Self::Unknown => (usize::MAX, 0),
            Self::OneOf(words) => {
                let shortest = words.iter().map(String::len).min().unwrap_or(0);
                (words.len(), usize::MAX - shortest)
            }
        };
        if rank(&other) < rank(&self) {
            other
        } else {
            self
        }
    }
}

/// What to keep with the saved query `value`, which [`super::check`] took: the words of which a document must have one, and
/// the numbers of words that it must all have.
#[must_use]
pub fn words_of(value: &serde_json::Value, mappings: &Mappings) -> (Vec<String>, Vec<i64>) {
    let query = json_tree::parse(&value.to_string()).ok();
    let query = query.and_then(|node| query::parse(&node).ok());
    let Some(query) = query else {
        return (Need::Unknown.into_words(), Vec::new());
    };
    let query = as_text::besides(&query, mappings).unwrap_or(query);
    let taken = mappings.for_saved();
    let mappings = taken.as_ref().unwrap_or(mappings);
    let query = aliased::query(&query, mappings, None);
    let mut all: Vec<i64> = every(&query, mappings)
        .iter()
        .map(|word| number(word))
        .collect();
    all.sort_unstable();
    all.dedup();
    all.truncate(MOST);
    (of_query(&query, mappings).into_words(), all)
}

/// The number that stands for `word`; another word may have it too.
#[must_use]
pub fn number(word: &str) -> i64 {
    routing::hash(word).into()
}

/// Words that a document must all have to match `query`.
fn every(query: &Query, mappings: &Mappings) -> Vec<String> {
    match query {
        Query::Bool(bool) => bool
            .must
            .iter()
            .chain(&bool.filter)
            .flat_map(|query| every(query, mappings))
            .collect(),
        Query::ConstantScore { filter, .. } => every(filter, mappings),
        Query::Boosting(query) => every(&query.positive, mappings),
        Query::FunctionScore(query) => every(&query.query, mappings),
        Query::Nested(query) => every(&query.query, mappings),
        Query::CombinedFields(query) => combined_fields::rewrite(mappings, query)
            .map_or_else(|_| Vec::new(), |query| every(&query, mappings)),
        Query::QueryString(query) => query_string::outline(mappings, query)
            .map_or_else(Vec::new, |query| every(&query, mappings)),
        Query::Match(query) => match by_word(mappings, query) {
            Some(words) => every(&words, mappings),
            None if query.operator == Operator::And => all_tokens(
                mappings,
                (&query.field, query.analyzer.as_deref(), Seeks::Words),
                &text(&query.query),
            ),
            None => only(of_query(&Query::Match(query.clone()), mappings)),
        },
        Query::MatchPhrase(query) => match by_word::phrase(mappings, query) {
            Some(words) => every(&words, mappings),
            None => all_tokens(
                mappings,
                (&query.field, query.analyzer.as_deref(), Seeks::Phrase),
                &text(&query.query),
            ),
        },
        Query::Term { .. } | Query::Terms { .. } | Query::CombinedWord(_) => {
            only(of_query(query, mappings))
        }
        _ => Vec::new(),
    }
}

/// The word of `need` when there is one alone.
fn only(need: Need) -> Vec<String> {
    match need {
        Need::OneOf(words) if words.len() == 1 => words,
        _ => Vec::new(),
    }
}

/// The tokens of `text` when each has a place of its own, where no other can stand.
fn all_tokens(mappings: &Mappings, field: (&str, Option<&str>, Seeks), text: &str) -> Vec<String> {
    let tokens = tokens(mappings, field, text);
    let has_choice = tokens.windows(2).any(|pair| pair[0].1 == pair[1].1);
    if has_choice {
        return only(Need::of(words(tokens)));
    }
    words(tokens)
}

fn words(tokens: Vec<(String, u32)>) -> Vec<String> {
    tokens.into_iter().map(|(word, _)| word).collect()
}

fn of_query(query: &Query, mappings: &Mappings) -> Need {
    if let Query::Match(Match {
        operator: Operator::And,
        ..
    })
    | Query::MatchPhrase(_) = query
        && let Some(longest) = every(query, mappings).into_iter().max_by_key(String::len)
    {
        return Need::of(vec![longest]);
    }
    let any = |queries: &[Query]| {
        let needs = queries.iter().map(|query| of_query(query, mappings));
        needs.reduce(Need::or).unwrap_or(Need::Unknown)
    };
    match query {
        Query::Term { field, value, .. } => exact(mappings, field, std::slice::from_ref(value)),
        Query::Terms { field, values, .. } => exact(mappings, field, values),
        Query::TermsSet(query) => exact(mappings, &query.field, &query.values),
        Query::Match(query) => match by_word(mappings, query) {
            Some(words) => of_query(&words, mappings),
            None => Need::of(words(tokens(
                mappings,
                (&query.field, query.analyzer.as_deref(), Seeks::Words),
                &text(&query.query),
            ))),
        },
        Query::MultiMatch(query) => any(&multi_match::queries(mappings, query)),
        Query::CombinedFields(query) => combined_fields::rewrite(mappings, query)
            .map_or(Need::Unknown, |query| of_query(&query, mappings)),
        Query::CombinedWord(query) => {
            let fields = query.fields.iter();
            Need::of(
                fields
                    .map(|(field, _)| word_of(field, &query.word))
                    .collect(),
            )
        }
        Query::QueryString(query) => query_string::outline(mappings, query)
            .map_or(Need::Unknown, |query| of_query(&query, mappings)),
        Query::Bool(bool) => of_bool(bool, mappings),
        Query::DisMax { queries, .. } => any(queries),
        Query::ConstantScore { filter, .. } => of_query(filter, mappings),
        Query::Boosting(query) => of_query(&query.positive, mappings),
        Query::FunctionScore(query) => of_query(&query.query, mappings),
        Query::Nested(query) => of_query(&query.query, mappings),
        _ => Need::Unknown,
    }
}

fn of_bool(bool: &Bool, mappings: &Mappings) -> Need {
    let every = bool.must.iter().chain(&bool.filter);
    let every = every
        .map(|query| of_query(query, mappings))
        .reduce(Need::stricter);
    let least = match &bool.minimum_should_match {
        Some(least) => minimum_should_match(least, bool.should.len()),
        None => usize::from(every.is_none()),
    };
    let every = every.unwrap_or(Need::Unknown);
    if least == 0 || bool.should.is_empty() {
        return every;
    }
    let some = bool.should.iter().map(|query| of_query(query, mappings));
    every.stricter(some.reduce(Need::or).unwrap_or(Need::Unknown))
}

/// One of `values` in the field at `path`, which must keep its values as they are.
fn exact(mappings: &Mappings, path: &str, values: &[serde_json::Value]) -> Need {
    if fields::is_metadata(path) {
        return Need::Unknown;
    }
    let words = values
        .iter()
        .map(|value| match fields::lookup(mappings, path)? {
            FieldType::Keyword => Some(mappings.normalize(path, text(value))),
            FieldType::Text(field) if field.typed.is_none() => Some(text(value)),
            FieldType::Long | FieldType::Integer | FieldType::Short | FieldType::Byte => {
                value.as_i64().map(|number| number.to_string())
            }
            FieldType::Boolean => value.as_bool().map(|flag| flag.to_string()),
            _ => None,
        });
    let words: Option<Vec<String>> = words.map(|word| Some(word_of(path, &word?))).collect();
    words.map_or(Need::Unknown, Need::of)
}

/// The words that `text` looks for in the field at `path`, with their places; none when its values are kept otherwise.
fn tokens(
    mappings: &Mappings,
    (path, analyzer, seeks): (&str, Option<&str>, Seeks),
    text: &str,
) -> Vec<(String, u32)> {
    let field = match fields::lookup(mappings, path) {
        Some(FieldType::Text(field)) => field,
        // The whole text is one value.
        Some(FieldType::Keyword) if analyzer.is_none() => {
            let word = only(exact(mappings, path, &[text.into()]));
            return word.into_iter().map(|word| (word, 0)).collect();
        }
        _ => return Vec::new(),
    };
    if field.typed.is_some() {
        return Vec::new();
    }
    let analyzer = mappings
        .query_analyzer(field, analyzer, seeks)
        .unwrap_or_else(|| field.analyzer_of(seeks));
    let tokens = analyzer.analyze(text).into_iter();
    tokens
        .map(|token| (word_of(path, &token.text), token.position))
        .collect()
}

fn word_of(path: &str, value: &str) -> String {
    format!("{path}{SEPARATOR}{value}")
}

/// The words of a `value` that a document has at `path`.
#[must_use]
pub fn of(path: &str, value: &Indexed) -> Vec<String> {
    match value {
        Indexed::Keyword(text) | Indexed::Column(text) => vec![word_of(path, text)],
        Indexed::Version(version) => vec![word_of(path, &version.shown())],
        Indexed::Long(number) => vec![word_of(path, &number.to_string())],
        Indexed::Bool(flag) => vec![word_of(path, &flag.to_string())],
        Indexed::Text(text, analyzer) => {
            let mut words = Vec::new();
            analyzer.each_of_values(&[text], |_, token| words.push(word_of(path, &token.text)));
            words
        }
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests;
