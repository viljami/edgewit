//! The full-text functions of SQL and PPL (ADR 0407), such as `match(field, 'words', operator='and')`: each is a query of the
//! search, with the parameters and the errors that OpenSearch's SQL plugin has for them.
//! <https://docs.opensearch.org/3.10/search-plugins/sql/full-text/>

use serde_json::{Map, Value, json};

use super::{Dialect, Expr};
use crate::{aggs::zone::Zone, sql::SqlError};

/// A full-text function.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Function {
    Match,
    MatchPhrase,
    MatchPhrasePrefix,
    MatchBoolPrefix,
    MultiMatch,
    SimpleQueryString,
    QueryString,
    /// `query('field:words')`: a query string that names its fields itself.
    Query,
    Wildcard,
}

/// What a parameter takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Takes {
    Text,
    Bool,
    Int,
    Float,
    Fuzziness,
    Operator,
    Rewrite,
    ZeroTerms,
    Flags,
    TimeZone,
    Type,
}

/// A call of a full-text function.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FullText {
    pub function: Function,
    /// Its name as the statement has it, in lower case.
    pub name: String,
    /// The field of a function that searches one.
    pub field: Option<Expr>,
    /// The fields of any other, each with its weight, if it has one. Empty for every field.
    pub fields: Vec<(String, Option<String>)>,
    pub query: String,
    /// Its other parameters, by their lowercase names, in the order written.
    pub options: Vec<(String, String)>,
    /// What `score(..., weight)` around it multiplies its scores with.
    pub weight: Option<String>,
}

const MATCHES: &[(&str, Takes)] = &[
    ("analyzer", Takes::Text),
    ("auto_generate_synonyms_phrase_query", Takes::Bool),
    ("boost", Takes::Float),
    ("fuzziness", Takes::Fuzziness),
    ("fuzzy_rewrite", Takes::Rewrite),
    ("fuzzy_transpositions", Takes::Bool),
    ("lenient", Takes::Bool),
    ("minimum_should_match", Takes::Text),
    ("max_expansions", Takes::Int),
    ("operator", Takes::Operator),
    ("prefix_length", Takes::Int),
    ("zero_terms_query", Takes::ZeroTerms),
];

const PHRASES: &[(&str, Takes)] = &[
    ("analyzer", Takes::Text),
    ("boost", Takes::Float),
    ("slop", Takes::Int),
    ("zero_terms_query", Takes::ZeroTerms),
];

const PHRASE_PREFIXES: &[(&str, Takes)] = &[
    ("analyzer", Takes::Text),
    ("boost", Takes::Float),
    ("max_expansions", Takes::Int),
    ("slop", Takes::Int),
    ("zero_terms_query", Takes::ZeroTerms),
];

const BOOL_PREFIXES: &[(&str, Takes)] = &[
    ("analyzer", Takes::Text),
    ("boost", Takes::Float),
    ("fuzziness", Takes::Fuzziness),
    ("fuzzy_rewrite", Takes::Rewrite),
    ("fuzzy_transpositions", Takes::Bool),
    ("max_expansions", Takes::Int),
    ("minimum_should_match", Takes::Text),
    ("operator", Takes::Operator),
    ("prefix_length", Takes::Int),
];

const MULTI_MATCHES: &[(&str, Takes)] = &[
    ("analyzer", Takes::Text),
    ("auto_generate_synonyms_phrase_query", Takes::Bool),
    ("boost", Takes::Float),
    ("cutoff_frequency", Takes::Float),
    ("fuzziness", Takes::Fuzziness),
    ("fuzzy_transpositions", Takes::Bool),
    ("lenient", Takes::Bool),
    ("max_expansions", Takes::Int),
    ("minimum_should_match", Takes::Text),
    ("operator", Takes::Operator),
    ("prefix_length", Takes::Int),
    ("slop", Takes::Int),
    ("tie_breaker", Takes::Float),
    ("type", Takes::Type),
    ("zero_terms_query", Takes::ZeroTerms),
];

const QUERY_STRINGS: &[(&str, Takes)] = &[
    ("allow_leading_wildcard", Takes::Bool),
    ("analyzer", Takes::Text),
    ("analyze_wildcard", Takes::Bool),
    ("auto_generate_synonyms_phrase_query", Takes::Bool),
    ("boost", Takes::Float),
    ("default_operator", Takes::Operator),
    ("enable_position_increments", Takes::Bool),
    ("escape", Takes::Bool),
    ("fuzziness", Takes::Fuzziness),
    ("fuzzy_max_expansions", Takes::Int),
    ("fuzzy_prefix_length", Takes::Int),
    ("fuzzy_rewrite", Takes::Rewrite),
    ("fuzzy_transpositions", Takes::Bool),
    ("lenient", Takes::Bool),
    ("max_determinized_states", Takes::Int),
    ("minimum_should_match", Takes::Text),
    ("phrase_slop", Takes::Int),
    ("quote_analyzer", Takes::Text),
    ("quote_field_suffix", Takes::Text),
    ("rewrite", Takes::Rewrite),
    ("tie_breaker", Takes::Float),
    ("time_zone", Takes::TimeZone),
    ("type", Takes::Type),
];

const SIMPLE_QUERY_STRINGS: &[(&str, Takes)] = &[
    ("analyzer", Takes::Text),
    ("analyze_wildcard", Takes::Bool),
    ("auto_generate_synonyms_phrase_query", Takes::Bool),
    ("boost", Takes::Float),
    ("default_operator", Takes::Operator),
    ("flags", Takes::Flags),
    ("fuzzy_max_expansions", Takes::Int),
    ("fuzzy_prefix_length", Takes::Int),
    ("fuzzy_transpositions", Takes::Bool),
    ("lenient", Takes::Bool),
    ("minimum_should_match", Takes::Text),
    ("quote_field_suffix", Takes::Text),
];

const WILDCARDS: &[(&str, Takes)] = &[
    ("boost", Takes::Float),
    ("case_insensitive", Takes::Bool),
    ("rewrite", Takes::Rewrite),
];

const FLAGS: &[&str] = &[
    "ALL",
    "NONE",
    "AND",
    "NOT",
    "OR",
    "PREFIX",
    "PHRASE",
    "PRECEDENCE",
    "ESCAPE",
    "WHITESPACE",
    "FUZZY",
    "NEAR",
    "SLOP",
];

const REWRITES: &[&str] = &[
    "constant_score",
    "scoring_boolean",
    "constant_score_boolean",
];

const TOP_TERMS: &[&str] = &["top_terms_", "top_terms_boost_", "top_terms_blended_freqs_"];

impl Function {
    /// The function that SQL calls `name`, in lower case.
    #[must_use]
    pub fn of_sql(name: &str) -> Option<Self> {
        Some(match name {
            "match" | "matchquery" | "match_query" => Self::Match,
            "match_phrase" | "matchphrase" | "matchphrasequery" => Self::MatchPhrase,
            "multi_match" | "multimatch" | "multimatchquery" => Self::MultiMatch,
            "query" => Self::Query,
            "wildcard_query" | "wildcardquery" => Self::Wildcard,
            other => return Self::of_ppl(other),
        })
    }

    /// The function that PPL calls `name`, in lower case.
    #[must_use]
    pub fn of_ppl(name: &str) -> Option<Self> {
        Some(match name {
            "match" => Self::Match,
            "match_phrase" => Self::MatchPhrase,
            "match_phrase_prefix" => Self::MatchPhrasePrefix,
            "match_bool_prefix" => Self::MatchBoolPrefix,
            "multi_match" => Self::MultiMatch,
            "simple_query_string" => Self::SimpleQueryString,
            "query_string" => Self::QueryString,
            _ => return None,
        })
    }

    /// Whether it is given a list of fields first, and not one field.
    #[must_use]
    pub fn has_fields(self) -> bool {
        matches!(
            self,
            Self::MultiMatch | Self::SimpleQueryString | Self::QueryString
        )
    }

    /// The query that it is, by its name in a search.
    fn query(self) -> &'static str {
        match self {
            Self::Match => "match",
            Self::MatchPhrase => "match_phrase",
            Self::MatchPhrasePrefix => "match_phrase_prefix",
            Self::MatchBoolPrefix => "match_bool_prefix",
            Self::MultiMatch => "multi_match",
            Self::SimpleQueryString => "simple_query_string",
            Self::QueryString | Self::Query => "query_string",
            Self::Wildcard => "wildcard",
        }
    }

    fn options(self) -> &'static [(&'static str, Takes)] {
        match self {
            Self::Match => MATCHES,
            Self::MatchPhrase => PHRASES,
            Self::MatchPhrasePrefix => PHRASE_PREFIXES,
            Self::MatchBoolPrefix => BOOL_PREFIXES,
            Self::MultiMatch => MULTI_MATCHES,
            Self::SimpleQueryString => SIMPLE_QUERY_STRINGS,
            Self::QueryString | Self::Query => QUERY_STRINGS,
            Self::Wildcard => WILDCARDS,
        }
    }
}

/// Whether some full-text function has a parameter `name`: a statement with any other name does not read.
#[must_use]
pub fn is_option(name: &str) -> bool {
    let all = [
        MATCHES,
        MULTI_MATCHES,
        QUERY_STRINGS,
        SIMPLE_QUERY_STRINGS,
        WILDCARDS,
    ];
    // OpenSearch reads this one in every function, and then refuses it.
    name == "default_field"
        || all
            .iter()
            .any(|options| options.iter().any(|(known, _)| *known == name))
}

/// The full-text function that SQL calls `score`, whose first argument is another of them.
#[must_use]
pub fn is_score(name: &str) -> bool {
    matches!(name, "score" | "scorequery" | "score_query")
}

impl FullText {
    /// The error of the function where no search can answer it.
    #[must_use]
    pub fn misplaced(&self, dialect: Dialect) -> SqlError {
        match dialect {
            Dialect::Sql => SqlError::internal(
                "UnsupportedOperationException",
                format!(
                    "OpenSearch defined function [{}] is only supported in WHERE and HAVING clause.",
                    self.name
                ),
            ),
            Dialect::Ppl => SqlError {
                reason: "Failed to prepare the query plan for execution.".to_owned(),
                ..SqlError::internal(
                    "SQLException",
                    "Relevance search query functions are only supported when they are pushed down"
                        .to_owned(),
                )
            },
        }
    }

    /// The query it stands for.
    ///
    /// # Errors
    ///
    /// The plugin's refusals: a parameter that the function does not have or has twice, a value that the parameter does not take,
    /// and something else than a field where the field stands.
    pub fn query(&self) -> Result<Value, SqlError> {
        for (at, (name, _)) in self.options.iter().enumerate() {
            if self.options[..at].iter().any(|(other, _)| other == name) {
                let twice = format!("Parameter '{name}' can only be specified once.");
                return Err(SqlError::semantic(twice));
            }
        }
        let mut body = Map::new();
        for (name, value) in &self.options {
            let known = self.function.options().iter();
            let Some((_, takes)) = known.copied().find(|(known, _)| known == name) else {
                let function = match self.function {
                    Function::Query => "query",
                    other => other.query(),
                };
                return Err(SqlError::semantic(format!(
                    "Parameter {name} is invalid for {function} function."
                )));
            };
            let value = takes.read(value).ok_or_else(|| {
                let limits = takes.limits(name);
                SqlError::internal(
                    "RuntimeException",
                    format!("Invalid {name} value: '{value}'. {limits}"),
                )
            })?;
            body.insert(name.clone(), value);
        }
        if let Some(weight) = &self.weight {
            let own = body.get("boost").and_then(Value::as_f64).unwrap_or(1.0);
            let weight = weight.parse::<f64>().unwrap_or(1.0);
            body.insert("boost".to_owned(), json!(own * weight));
        }
        let query = self.function.query();
        if !self.function.has_fields() && self.function != Function::Query {
            let Some(Expr::Field(field)) = &self.field else {
                let what = format!("[{}] of a computed value", self.name);
                return Err(SqlError::unsupported(&what));
            };
            let (key, text) = match self.function {
                Function::Wildcard => ("value", wildcard_of(&self.query)),
                _ => ("query", self.query.clone()),
            };
            body.insert(key.to_owned(), text.into());
            return Ok(json!({query: {field: body}}));
        }
        body.insert("query".to_owned(), self.query.clone().into());
        let fields = self.fields.iter().map(|(name, weight)| match weight {
            Some(weight) => format!("{name}^{weight}"),
            None => name.clone(),
        });
        let fields: Vec<String> = fields.collect();
        if !fields.is_empty() {
            body.insert("fields".to_owned(), json!(fields));
        }
        Ok(json!({query: body}))
    }
}

/// The pattern of `wildcard_query`: SQL's `%` and `_` stand beside `*` and `?`, and `\` keeps them as they are.
fn wildcard_of(pattern: &str) -> String {
    let mut out = String::new();
    let mut chars = pattern.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if let Some(literal) = chars.next_if(|next| matches!(next, '%' | '_')) {
                    out.push(literal);
                } else {
                    out.push(c);
                }
            }
            '%' => out.push('*'),
            '_' => out.push('?'),
            other => out.push(other),
        }
    }
    out
}

impl Takes {
    /// `text` as the query takes it; `None` where it is not one of its values.
    fn read(self, text: &str) -> Option<Value> {
        match self {
            Self::Text => Some(text.into()),
            Self::Bool => {
                let is_true = text.eq_ignore_ascii_case("true");
                (is_true || text.eq_ignore_ascii_case("false")).then(|| is_true.into())
            }
            Self::Int => text.parse::<i32>().ok().map(Value::from),
            Self::Float => text.parse::<f64>().ok().map(Value::from),
            Self::Fuzziness => Some(text.to_ascii_uppercase().into()),
            Self::Operator => ["AND", "OR"]
                .iter()
                .find(|known| known.eq_ignore_ascii_case(text))
                .map(|known| (*known).into()),
            Self::Rewrite => is_rewrite(&text.to_ascii_lowercase()).then(|| text.into()),
            // `null` is Java's name for no answer at all.
            Self::ZeroTerms => match text.to_ascii_lowercase().as_str() {
                "none" | "null" => Some("none".into()),
                "all" => Some("all".into()),
                _ => None,
            },
            Self::Flags => {
                let upper = text.to_ascii_uppercase();
                let known = upper.split('|').all(|flag| FLAGS.contains(&flag));
                known.then(|| upper.into())
            }
            Self::TimeZone => Zone::parse(text).map(|_| text.into()),
            Self::Type => Some(text.to_ascii_lowercase().into()),
        }
    }

    /// What the values of the parameter `name` are, as the plugin's error says.
    fn limits(self, name: &str) -> String {
        match (name, self) {
            ("boost", _) => "Accepts only floating point values greater than 0.",
            ("tie_breaker", _) => "Accepts only floating point values in range 0 to 1.",
            (_, Self::Float) => "Accepts only floating point values.",
            (_, Self::Int) => "Accepts only integer values.",
            (_, Self::Bool) => "Accepts only boolean values: 'true' or 'false'.",
            (_, Self::Operator) => "Available values are: OR, AND.",
            (_, Self::ZeroTerms) => "Available values are: NONE, ALL, NULL.",
            (_, Self::Rewrite) => {
                "Available values are: constant_score, scoring_boolean, constant_score_boolean, top_terms_X, top_terms_boost_X, top_terms_blended_freqs_X, where X is an integer value."
            }
            (_, Self::TimeZone) => {
                "For more information, follow this link: https://docs.oracle.com/javase/8/docs/api/java/time/ZoneId.html#of-java.lang.String-"
            }
            (_, Self::Flags) => {
                return format!(
                    "Available values are: {} and any combinations of these separated by '|'.",
                    FLAGS.join(", ")
                );
            }
            (_, Self::Text | Self::Fuzziness | Self::Type) => "",
        }
        .to_owned()
    }
}

fn is_rewrite(name: &str) -> bool {
    let is_top = |start: &str| {
        let size = name.strip_prefix(start);
        size.is_some_and(|size| size.parse::<u32>().is_ok())
    };
    REWRITES.contains(&name) || TOP_TERMS.iter().any(|start| is_top(start))
}

#[cfg(test)]
mod tests;
