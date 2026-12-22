//! The terms a query looks for, by field, to mark in a hit's `highlight` ([`super`]).

use serde_json::Value;

use super::super::{
    fuzzy::{self, Rule, edits},
    lucene_regex::{self, Regex},
    query::Query,
    query_string::{
        ast::unescape,
        syntax::{self, Node, Occur},
    },
    term_pattern::Kind,
};
use crate::catalog::glob_matches;

/// What a word of a field's value must be to be marked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Word {
    /// A lowercased word.
    Exact(String),
    /// Query text a field's analyzer cuts into words, and its lowercased words.
    Text(String, Vec<String>),
    /// A lowercased prefix.
    Prefix(String),
    /// A lowercased pattern where `*` is any run of characters.
    Glob(String),
    /// A regular expression, which must match the whole word.
    Regex(Box<Regex>),
    /// A lowercased term and how many edits away a word may be.
    Fuzzy(String, Rule),
}

/// A word to mark and the fields it counts on (`None`: every field).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Matcher {
    pub fields: Option<Vec<String>>,
    pub word: Word,
    /// A whole value given verbatim (`term` on a keyword), marked as one piece.
    pub whole: Option<String>,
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

    /// Whether `word` (lowercased) is one this matcher marks.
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
        }
    }
}

/// The matcher of a fuzzy term: its words within the edits it allows.
fn fuzzy_word(value: &str, options: &fuzzy::Options) -> Word {
    Word::Fuzzy(
        value.to_lowercase(),
        Rule {
            max_edits: options.fuzziness.distance(value),
            prefix_length: usize::try_from(options.prefix_length).unwrap_or(0),
            transpositions: options.transpositions,
        },
    )
}

/// The matchers of every positive clause of `query`; `must_not` clauses mark nothing.
#[must_use]
pub fn of(query: &Query) -> Vec<Matcher> {
    let mut out = Vec::new();
    collect(query, &mut out);
    out
}

fn collect(query: &Query, out: &mut Vec<Matcher>) {
    match query {
        Query::Term { field, value, .. } => out.push(term(field, value)),
        Query::Terms { field, values, .. } => {
            out.extend(values.iter().map(|value| term(field, value)));
        }
        Query::Bool(bool) => {
            for clause in bool.must.iter().chain(&bool.should).chain(&bool.filter) {
                collect(clause, out);
            }
        }
        Query::Match(query) => {
            let fields = Some(vec![query.field.clone()]);
            let mut split = split_words(&text(&query.query));
            let last = split.pop_if(|_| query.last_is_prefix);
            near_words(fields.clone(), split, query.fuzzy.as_ref(), out);
            out.extend(last.map(|last| matcher(fields, Word::Prefix(last))));
        }
        Query::MatchPhrase(query) => {
            words(
                Some(std::slice::from_ref(&query.field)),
                &text(&query.query),
                out,
            );
        }
        Query::PhrasePrefix(query) => {
            let fields = Some(vec![query.field.clone()]);
            let mut split = split_words(&query.query);
            let last = split.pop();
            near_words(fields.clone(), split, None, out);
            if let Some(last) = last {
                out.push(matcher(fields, Word::Prefix(last)));
            }
        }
        Query::MultiMatch(query) => {
            let split = split_words(&text(&query.query));
            near_words(names(&query.fields), split, query.fuzzy.as_ref(), out);
        }
        Query::Fuzzy(query) => {
            let fields = query
                .fields
                .iter()
                .map(|(field, _)| field.clone())
                .collect();
            out.push(matcher(
                Some(fields),
                fuzzy_word(&query.value, &query.options),
            ));
        }
        Query::TermPattern(pattern) => {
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
            out.push(matcher(Some(vec![pattern.field.clone()]), word));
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
        Query::MatchAll { .. }
        | Query::Range(_)
        | Query::Exists { .. }
        | Query::Ids { .. }
        | Query::Geo { .. } => {}
    }
}

fn syntax_node(occur: Occur, node: &Node, fields: Option<&Vec<String>>, out: &mut Vec<Matcher>) {
    if occur == Occur::MustNot {
        return;
    }
    let on = |field: &Option<String>| {
        field
            .clone()
            .map(|field| vec![field])
            .or_else(|| fields.cloned())
    };
    match node {
        Node::Term { field, text, .. } | Node::Phrase { field, text, .. } => {
            words(on(field).as_deref(), &unescape(text), out);
        }
        Node::Words { words: run } => words(fields.map(Vec::as_slice), &run.join(" "), out),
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
            out.push(matcher(on(field), fuzzy_word(text, &options)));
        }
        Node::Regex { field, pattern, .. } => {
            if let Ok(regex) = Regex::new(&pattern.to_lowercase(), lucene_regex::ALL, false) {
                out.push(matcher(on(field), Word::Regex(Box::new(regex))));
            }
        }
        Node::Pattern { field, pattern, .. } => {
            let pattern = unescape(pattern).to_lowercase().replace('?', "*");
            out.push(matcher(on(field), Word::Glob(pattern)));
        }
        Node::Group { field, clauses, .. } => {
            let inner = on(field);
            for (occur, node) in clauses {
                syntax_node(*occur, node, inner.as_ref(), out);
            }
        }
        Node::Range { .. } | Node::Exists { .. } | Node::All => {}
    }
}

/// `term` and `terms`: the value as a word, and verbatim as a whole value.
fn term(field: &str, value: &Value) -> Matcher {
    let text = text(value);
    Matcher {
        fields: Some(vec![field.to_owned()]),
        word: Word::Exact(text.to_lowercase()),
        whole: Some(text),
    }
}

fn words(fields: Option<&[String]>, text: &str, out: &mut Vec<Matcher>) {
    out.push(matcher(
        fields.map(<[String]>::to_vec),
        Word::Text(text.to_owned(), split_words(text)),
    ));
}

/// The words `split` of `text`, or with `fuzzy` the words near them.
fn near_words(
    fields: Option<Vec<String>>,
    split: Vec<String>,
    fuzzy: Option<&fuzzy::Options>,
    out: &mut Vec<Matcher>,
) {
    match fuzzy {
        Some(options) => out.extend(
            split
                .iter()
                .map(|word| matcher(fields.clone(), fuzzy_word(word, options))),
        ),
        None if split.is_empty() => {}
        None => out.push(matcher(fields, Word::Text(split.join(" "), split))),
    }
}

fn matcher(fields: Option<Vec<String>>, word: Word) -> Matcher {
    Matcher {
        fields,
        word,
        whole: None,
    }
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
