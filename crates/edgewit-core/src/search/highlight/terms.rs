//! What a query looks for, by field, to mark in a hit's `highlight` ([`super`]): words of a `text` value, and whole
//! `keyword` values.

use std::ops::{Bound, RangeBounds};

use serde_json::Value;

use super::super::{
    fuzzy::{self, Rule, edits},
    lucene_regex::{self, Regex},
    query::{Query, Range},
    query_string::{
        ast::unescape,
        syntax::{self, Node, Occur},
    },
    term_pattern::{self, Kind, TermPattern},
};
use crate::catalog::glob_matches;

/// What a word, or a whole `keyword` value, must be to be marked. Words are compared lowercased, whole values as they
/// are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Word {
    /// This text.
    Exact(String),
    /// Query text a field's analyzer cuts into words, and its lowercased words.
    Text(String, Vec<String>),
    /// A lowercased prefix.
    Prefix(String),
    /// A lowercased pattern where `*` is any run of characters.
    Glob(String),
    /// A regular expression, which must match the whole word.
    Regex(Box<Regex>),
    /// A term and how many edits away a word may be.
    Fuzzy(String, Rule),
    /// A pattern, by the rules of the query it comes from.
    Pattern(term_pattern::Matcher),
    /// Between two texts.
    Range(Bound<String>, Bound<String>),
}

/// What a query marks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Matchers {
    /// In `text` values.
    pub words: Vec<Matcher>,
    /// Whole `keyword` values.
    pub values: Vec<Matcher>,
}

impl Matchers {
    fn word(&mut self, fields: Option<Vec<String>>, word: Word) {
        self.words.push(Matcher { fields, word });
    }

    fn value(&mut self, fields: Option<Vec<String>>, word: Word) {
        self.values.push(Matcher { fields, word });
    }

    /// A pattern on whole values; one that does not parse marks nothing.
    fn pattern(&mut self, fields: Option<Vec<String>>, pattern: &TermPattern) {
        if let Ok(matcher) = term_pattern::Matcher::new(pattern) {
            self.value(fields, Word::Pattern(matcher));
        }
    }
}

/// A word to mark and the fields it counts on (`None`: every field).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Matcher {
    pub fields: Option<Vec<String>>,
    pub word: Word,
}

impl Matcher {
    /// Whether this matcher counts on `field`.
    #[must_use]
    pub fn on(&self, field: &str) -> bool {
        self.fields.as_ref().is_none_or(|fields| {
            fields
                .iter()
                .any(|pattern| pattern == "*" || glob_matches(pattern, field))
        })
    }

    /// The text this matcher's words come from, if a field's analyzer reads it.
    #[must_use]
    pub fn text(&self) -> Option<&str> {
        match &self.word {
            Word::Text(text, _) => Some(text),
            _ => None,
        }
    }

    /// Whether `word` (lowercased, unless it is a whole value) is one this matcher marks.
    #[must_use]
    pub fn marks(&self, word: &str) -> bool {
        match &self.word {
            Word::Exact(term) => term == word,
            Word::Text(_, words) => words.iter().any(|term| term == word),
            Word::Prefix(prefix) => word.starts_with(prefix.as_str()),
            Word::Glob(pattern) => glob_matches(pattern, word),
            Word::Regex(regex) => regex.is_match(word),
            Word::Fuzzy(term, rule) => {
                let (term, word): (Vec<char>, Vec<char>) =
                    (term.chars().collect(), word.chars().collect());
                let prefix = rule.prefix_length.min(term.len());
                word.get(..prefix) == term.get(..prefix)
                    && word.len() >= prefix
                    && edits(&term[prefix..], &word[prefix..], *rule).is_some()
            }
            Word::Pattern(pattern) => pattern.matches(word),
            Word::Range(low, high) => {
                let low = low.as_ref().map(String::as_str);
                let high = high.as_ref().map(String::as_str);
                RangeBounds::<str>::contains(&(low, high), word)
            }
        }
    }
}

/// A fuzzy term: the words within the edits it allows.
fn fuzzy_word(value: &str, options: &fuzzy::Options) -> Word {
    Word::Fuzzy(
        value.to_owned(),
        Rule {
            max_edits: options.fuzziness.distance(value),
            prefix_length: usize::try_from(options.prefix_length).unwrap_or(0),
            transpositions: options.transpositions,
        },
    )
}

/// The matchers of every positive clause of `query`; `must_not` clauses mark nothing.
#[must_use]
pub fn of(query: &Query) -> Matchers {
    let mut out = Matchers::default();
    collect(query, &mut out);
    out
}

fn collect(query: &Query, out: &mut Matchers) {
    match query {
        Query::Term { field, value, .. } => term(field, value, out),
        Query::Terms { field, values, .. } => {
            for value in values {
                term(field, value, out);
            }
        }
        Query::Bool(bool) => {
            for clause in bool.must.iter().chain(&bool.should).chain(&bool.filter) {
                collect(clause, out);
            }
        }
        Query::Match(query) => {
            let fields = Some(vec![query.field.clone()]);
            let text = text(&query.query);
            if query.last_is_prefix {
                started(fields, &text, query.fuzzy.as_ref(), out);
            } else {
                near(fields, &text, query.fuzzy.as_ref(), out);
            }
        }
        Query::MatchPhrase(query) => {
            words(Some(vec![query.field.clone()]), &text(&query.query), out);
        }
        Query::PhrasePrefix(query) => {
            started(Some(vec![query.field.clone()]), &query.query, None, out);
        }
        Query::MultiMatch(query) => {
            near(
                names(&query.fields),
                &text(&query.query),
                query.fuzzy.as_ref(),
                out,
            );
        }
        Query::Fuzzy(query) => {
            let fields = names(&query.fields);
            fuzzy_term(fields, &query.value, &query.options, out);
        }
        Query::TermPattern(pattern) => {
            let fields = Some(vec![pattern.field.clone()]);
            out.pattern(fields.clone(), pattern);
            let value = pattern.value.to_lowercase();
            let word = match pattern.kind {
                Kind::Prefix => Word::Prefix(value),
                Kind::Wildcard => Word::Glob(value.replace('?', "*")),
                Kind::Regexp(flags) => {
                    match Regex::new(&pattern.value, flags, pattern.case_insensitive) {
                        Ok(regex) => Word::Regex(Box::new(regex)),
                        Err(_) => return,
                    }
                }
            };
            out.word(fields, word);
        }
        Query::QueryString(query) => {
            let rules = super::super::query_string::rules(query);
            if let Ok(clauses) = syntax::parse_with(&query.query, rules) {
                let fields = names(&query.fields);
                for (occur, node) in &clauses {
                    syntax_node(*occur, node, fields.as_ref(), out);
                }
            }
        }
        Query::DisMax { queries, .. } => {
            for query in queries {
                collect(query, out);
            }
        }
        Query::ConstantScore { filter, .. } => collect(filter, out),
        Query::Nested(nested) => collect(&nested.query, out),
        Query::Range(range) => {
            let (low, high) = bounds(range);
            out.value(Some(vec![range.field.clone()]), Word::Range(low, high));
        }
        Query::MatchAll { .. } | Query::Exists { .. } | Query::Ids { .. } | Query::Geo { .. } => {}
    }
}

fn syntax_node(occur: Occur, node: &Node, fields: Option<&Vec<String>>, out: &mut Matchers) {
    if occur == Occur::MustNot {
        return;
    }
    let on = |field: &Option<String>| {
        field
            .clone()
            .map(|field| vec![field])
            .or_else(|| fields.cloned())
    };
    let pattern = |kind, value: &str| TermPattern {
        kind,
        field: String::new(),
        value: value.to_owned(),
        case_insensitive: false,
        boost: 1.0,
    };
    match node {
        Node::Term { field, text, .. } | Node::Phrase { field, text, .. } => {
            words(on(field), text, out);
        }
        Node::Words { words: run } => words(fields.cloned(), &run.join(" "), out),
        Node::Fuzzy {
            field,
            text,
            similarity,
            ..
        } => {
            let mut options = fuzzy::Options::default();
            if let Some(edits) = similarity {
                options.fuzziness = fuzzy::Fuzziness::Edits(*edits);
            }
            fuzzy_term(on(field), text, &options, out);
        }
        Node::Regex {
            field,
            pattern: regex,
            ..
        } => {
            out.pattern(on(field), &pattern(Kind::Regexp(lucene_regex::ALL), regex));
            if let Ok(regex) = Regex::new(&regex.to_lowercase(), lucene_regex::ALL, false) {
                out.word(on(field), Word::Regex(Box::new(regex)));
            }
        }
        Node::Pattern {
            field,
            pattern: glob,
            ..
        } => {
            out.pattern(on(field), &pattern(Kind::Wildcard, glob));
            let glob = unescape(glob).to_lowercase().replace('?', "*");
            out.word(on(field), Word::Glob(glob));
        }
        Node::Group { field, clauses, .. } => {
            let inner = on(field);
            for (occur, node) in clauses {
                syntax_node(*occur, node, inner.as_ref(), out);
            }
        }
        Node::Range {
            field,
            lower,
            upper,
            include_lower,
            include_upper,
            ..
        } => {
            let word = Word::Range(
                bound(lower.clone(), *include_lower),
                bound(upper.clone(), *include_upper),
            );
            out.value(on(field), word);
        }
        Node::Exists { .. } | Node::All => {}
    }
}

fn bounds(range: &Range) -> (Bound<String>, Bound<String>) {
    let bound = |included: &Option<Value>, excluded: &Option<Value>| match excluded {
        Some(_) => self::bound(excluded.as_ref().map(text), false),
        None => self::bound(included.as_ref().map(text), true),
    };
    (bound(&range.gte, &range.gt), bound(&range.lte, &range.lt))
}

fn bound(text: Option<String>, included: bool) -> Bound<String> {
    match text {
        Some(text) if included => Bound::Included(text),
        Some(text) => Bound::Excluded(text),
        None => Bound::Unbounded,
    }
}

/// `term` and `terms`: the value.
fn term(field: &str, value: &Value, out: &mut Matchers) {
    let fields = Some(vec![field.to_owned()]);
    let text = text(value);
    out.word(fields.clone(), Word::Exact(text.to_lowercase()));
    out.value(fields, Word::Exact(text));
}

/// The words of `text`, or all of it.
fn words(fields: Option<Vec<String>>, text: &str, out: &mut Matchers) {
    out.word(
        fields.clone(),
        Word::Text(text.to_owned(), split_words(text)),
    );
    out.value(fields, Word::Exact(text.to_owned()));
}

/// The words of `text`, or with `fuzzy` the words near them, or all of it.
fn near(
    fields: Option<Vec<String>>,
    text: &str,
    fuzzy: Option<&fuzzy::Options>,
    out: &mut Matchers,
) {
    let Some(options) = fuzzy else {
        return words(fields, text, out);
    };
    for word in split_words(text) {
        out.word(fields.clone(), fuzzy_word(&word, options));
    }
    out.value(fields, fuzzy_word(text, options));
}

/// As [`near`], where the last word is the start of one, or `text` the start of a value.
fn started(
    fields: Option<Vec<String>>,
    text: &str,
    fuzzy: Option<&fuzzy::Options>,
    out: &mut Matchers,
) {
    let mut split = split_words(text);
    let last = split.pop();
    for word in split {
        let word = match fuzzy {
            Some(options) => fuzzy_word(&word, options),
            None => Word::Text(word.clone(), vec![word]),
        };
        out.word(fields.clone(), word);
    }
    if let Some(last) = last {
        out.word(fields.clone(), Word::Prefix(last));
    }
    out.value(fields, Word::Prefix(text.to_owned()));
}

fn fuzzy_term(
    fields: Option<Vec<String>>,
    text: &str,
    options: &fuzzy::Options,
    out: &mut Matchers,
) {
    out.word(fields.clone(), fuzzy_word(&text.to_lowercase(), options));
    out.value(fields, fuzzy_word(text, options));
}

/// Field names without their boosts; none means every field.
fn names(fields: &[(String, f32)]) -> Option<Vec<String>> {
    (!fields.is_empty()).then(|| fields.iter().map(|(name, _)| name.clone()).collect())
}

fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// The lowercased words of `text`: runs of letters and digits.
#[must_use]
pub fn split_words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect()
}
