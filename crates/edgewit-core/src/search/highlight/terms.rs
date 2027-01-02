//! What a query looks for, by field, to mark in a hit's `highlight` ([`super`]): tokens of a `text` field, and the
//! values of a `keyword` one, as the query searches the index for them.

use std::convert::Infallible;

use serde_json::Value;

use super::{
    super::{
        by_word::{self, by_word},
        combined_fields, common_terms,
        compile::text,
        full_text::MatchPhrase,
        fuzzy::{Fuzzy, Rule, edits},
        intervals, multi_match, normalized,
        phrase_prefix::PhrasePrefix,
        places::Places,
        query::Query,
        query_string, runs, span_query,
        spans::Part,
        term_pattern::{self, Kind, TermPattern},
    },
    marker::Token,
    phrase::Phrase,
    spans,
};
use crate::{
    fields,
    mapping::{FieldType, Mappings, Seeks},
};

/// What a token must be to be marked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Word {
    /// This text.
    Exact(String),
    /// A term and how many edits away a token may be.
    Fuzzy(String, Rule),
    /// A pattern or a range, by the rules of the query it comes from.
    Pattern(term_pattern::Matcher),
    /// One of these.
    Any(Vec<Word>),
}

impl Word {
    /// Whether `token` is one.
    #[must_use]
    pub fn is(&self, token: &str) -> bool {
        match self {
            Self::Exact(term) => term == token,
            Self::Fuzzy(term, rule) => {
                let (term, token): (Vec<char>, Vec<char>) =
                    (term.chars().collect(), token.chars().collect());
                let prefix = rule.prefix_length.min(term.len());
                token.get(..prefix) == term.get(..prefix)
                    && token.len() >= prefix
                    && edits(&term[prefix..], &token[prefix..], *rule).is_some()
            }
            Self::Pattern(pattern) => pattern.matches(token),
            Self::Any(words) => words.iter().any(|word| word.is(token)),
        }
    }

    /// Gives `take` each of the words that this one stands for.
    pub fn each<'a>(&'a self, take: &mut impl FnMut(&'a Self)) {
        match self {
            Self::Any(words) => words.iter().for_each(|word| word.each(take)),
            word => take(word),
        }
    }
}

/// What to mark, and the field the query looks for it in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Matcher {
    pub field: String,
    find: Find,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Find {
    Word(Word),
    Phrase(Phrase),
    Span(Part<Word>),
}

impl Matcher {
    /// The word that it looks for, wherever it is; `None` for one that looks for several beside each other.
    #[must_use]
    pub fn word(&self) -> Option<&Word> {
        match &self.find {
            Find::Word(word) => Some(word),
            Find::Phrase(_) | Find::Span(_) => None,
        }
    }

    /// All the words that it looks for.
    #[must_use]
    pub fn words(&self) -> Vec<&Word> {
        match &self.find {
            Find::Word(word) => vec![word],
            Find::Phrase(phrase) => phrase.words.iter().collect(),
            Find::Span(span) => span.words(),
        }
    }

    /// Gives `take` every place in `tokens` where words stand as this matcher asks, if it looks for several.
    pub fn places(&self, tokens: &[Token<'_>], take: &mut impl FnMut(Place<'_>)) {
        match &self.find {
            Find::Word(_) => {}
            Find::Phrase(phrase) => phrase.places(tokens, take),
            Find::Span(span) => spans::places(span, tokens, take),
        }
    }

    /// Whether `token` is one of the words that it looks for.
    #[must_use]
    pub fn has(&self, token: &str) -> bool {
        match &self.find {
            Find::Word(word) => word.is(token),
            Find::Phrase(phrase) => phrase.words.iter().any(|word| word.is(token)),
            Find::Span(span) => span.words().into_iter().any(|word| word.is(token)),
        }
    }
}

impl Matcher {
    /// This one without the start of a word that `match_phrase_prefix` ends with, when no token starts so. OpenSearch
    /// then has `plain` look for the words before it alone.
    #[must_use]
    pub fn without_start(&self, tokens: &[Token<'_>]) -> Option<Self> {
        let Find::Phrase(phrase) = &self.find else {
            return None;
        };
        let (start, words) = phrase.words.split_last()?;
        let is_start = matches!(start, Word::Pattern(_)) && !words.is_empty();
        if !is_start || tokens.iter().any(|token| start.is(&token.text)) {
            return None;
        }
        Some(Self {
            field: self.field.clone(),
            find: Find::Phrase(Phrase {
                words: words.to_vec(),
                ..*phrase
            }),
        })
    }
}

/// Where words stand near each other.
pub struct Place<'a> {
    /// The positions of the first and the last of them.
    pub first: usize,
    pub last: usize,
    /// The places of theirs among the tokens of the field.
    pub tokens: &'a [usize],
}

/// The matchers of every positive clause of `query` on an index with `mappings`; `must_not` clauses mark nothing.
#[must_use]
pub fn of(query: &Query, mappings: &Mappings) -> Vec<Matcher> {
    let mut found = Collector {
        mappings,
        matchers: Vec::new(),
    };
    found.collect(query);
    found.matchers
}

struct Collector<'a> {
    mappings: &'a Mappings,
    matchers: Vec<Matcher>,
}

impl Collector<'_> {
    fn combined_word(&mut self, query: &combined_fields::Word) {
        for (field, _) in &query.fields {
            self.word(field, Word::Exact(query.word.clone()));
        }
    }

    fn each<'q>(&mut self, queries: impl IntoIterator<Item = &'q Query>) {
        for query in queries {
            self.collect(query);
        }
    }

    fn collect(&mut self, query: &Query) {
        match query {
            Query::Term { field, value, .. } => self.exact(field, value),
            Query::Terms { field, values, .. }
            | Query::TermsSet(crate::search::covering::TermsSet { field, values, .. }) => {
                for value in values {
                    self.exact(field, value);
                }
            }
            Query::Bool(bool) => {
                let clauses = bool.must.iter().chain(&bool.should).chain(&bool.filter);
                clauses.for_each(|clause| self.collect(clause));
            }
            Query::Match(query) => {
                if let Some(words) = by_word(self.mappings, query) {
                    return self.collect(&words);
                }
                let analyzer = query.analyzer.as_deref();
                for (token, _) in
                    self.tokens(&query.field, analyzer, &text(&query.query), Seeks::Words)
                {
                    self.word(&query.field, Word::Exact(token));
                }
            }
            Query::MatchPhrase(query) => match by_word::phrase(self.mappings, query) {
                Some(words) => self.collect(&words),
                None => self.match_phrase(query),
            },
            Query::PhrasePrefix(query) => match by_word::phrase_prefix(self.mappings, query) {
                Some(words) => self.collect(&words),
                None => self.phrase_prefix(query),
            },
            Query::Places(query) => self.places(query),
            Query::Spans(query) => {
                let span = spans::of_span(&query.field, &query.span);
                self.add(&query.field, Find::Span(span));
            }
            Query::Span(query) => self.span(&query.rule),
            Query::MultiMatch(query) => self.each(&multi_match::queries(self.mappings, query)),
            Query::CombinedFields(query) => {
                if let Ok(words) = combined_fields::rewrite(self.mappings, query) {
                    self.collect(&words);
                }
            }
            Query::CommonTerms(query) => {
                for word in common_terms::words(self.mappings, query).unwrap_or_default() {
                    self.word(&query.field, Word::Exact(word));
                }
            }
            Query::CombinedWord(query) => self.combined_word(query),
            Query::Blended(query) => {
                for (field, word, _) in query.each() {
                    self.word(field, Word::Exact(word.to_owned()));
                }
            }
            Query::Fuzzy(query) => self.fuzzy(query),
            Query::Intervals(query) => {
                for (field, word) in intervals::words(self.mappings, query) {
                    self.word(&field, word);
                }
            }
            Query::TermPattern(query) => self.pattern(query),
            Query::QueryString(query) => {
                if let Some(query) = query_string::outline(self.mappings, query) {
                    self.collect(&query);
                }
            }
            Query::DisMax { queries, .. } => self.each(queries),
            Query::ConstantScore { filter, .. } | Query::Outside(filter) => self.collect(filter),
            Query::Boosting(query) => self.collect(&query.positive),
            Query::FunctionScore(query) => self.collect(&query.query),
            Query::ScriptScore(query) => self.collect(&query.query),
            Query::Ltr(ltr) => self.each(ltr.queries()),
            Query::Nested(nested) => self.collect(&nested.query),
            Query::Range(range) => {
                let (low, high) = normalized::range(self.mappings, range).texts();
                let matcher = term_pattern::Matcher::between(low, high);
                self.word(&range.field, Word::Pattern(matcher));
            }
            Query::MatchAll { .. }
            | Query::InBitmap(_)
            | Query::AllFields(_)
            | Query::Showing(_)
            | Query::MatchNone
            | Query::Exists { .. }
            | Query::Ids { .. }
            | Query::Knn(_)
            | Query::RankFeature(_)
            | Query::NeuralSparse(_)
            | Query::DistanceFeature(_)
            | Query::Refused(_)
            | Query::Script(_)
            | Query::Percolate(_)
            | Query::Related(_)
            | Query::ParentId(_)
            | Query::Geo { .. }
            | Query::Shape(_)
            // OpenSearch shows none of the words that it chose.
            | Query::MoreLikeThis(_) => {}
        }
    }

    fn add(&mut self, field: &str, find: Find) {
        // The index has ids in another form than the text of a request.
        if field == "_id" {
            return;
        }
        // Values of other fields are not marked, nor looked for as text.
        let mapped = fields::lookup(self.mappings, field);
        if let Some(FieldType::Text(_) | FieldType::Keyword) = mapped {
            self.matchers.push(Matcher {
                field: field.to_owned(),
                find,
            });
        }
    }

    fn span(&mut self, rule: &span_query::Rule) {
        let span = spans::of_rule(self.mappings, rule);
        if span.is_masked() {
            let words = span.words().into_iter();
            return words.for_each(|(field, word)| self.word(field, word.clone()));
        }
        let span = span.map(&mut |(_, word)| Ok::<_, Infallible>(word.clone()));
        let Ok(span) = span;
        self.add(rule.field(), Find::Span(span));
    }

    fn exact(&mut self, field: &str, value: &Value) {
        let word = self.mappings.normalize(field, text(value));
        self.word(field, Word::Exact(word));
    }

    fn word(&mut self, field: &str, word: Word) {
        self.add(field, Find::Word(word));
    }

    /// What the query looks for in `field`: the tokens of `text`, or all of it in a field that is not `text`.
    fn tokens(
        &self,
        field: &str,
        analyzer: Option<&str>,
        text: &str,
        seeks: Seeks,
    ) -> Vec<(String, u32)> {
        let Some(FieldType::Text(field)) = fields::lookup(self.mappings, field) else {
            return vec![(text.to_owned(), 0)];
        };
        let analyzer = self
            .mappings
            .query_analyzer(field, analyzer, seeks)
            .unwrap_or_else(|| field.analyzer_of(seeks));
        let tokens = analyzer.analyze(text).into_iter();
        tokens.map(|token| (token.text, token.position)).collect()
    }

    fn match_phrase(&mut self, query: &MatchPhrase) {
        let tokens = self.tokens(
            &query.field,
            query.analyzer.as_deref(),
            &text(&query.query),
            Seeks::Phrase,
        );
        let (words, places): (_, Vec<u32>) = tokens
            .into_iter()
            .map(|(token, place)| (Word::Exact(token), place))
            .unzip();
        self.near(&query.field, words, &places, query.slop);
    }

    /// The last word is the start of one. Only text has such phrases.
    fn phrase_prefix(&mut self, query: &PhrasePrefix) {
        let mapped = fields::lookup(self.mappings, &query.field);
        if !matches!(mapped, Some(FieldType::Text(_))) {
            return;
        }
        let mut tokens = self.tokens(
            &query.field,
            query.analyzer.as_deref(),
            &query.query,
            Seeks::Phrase,
        );
        let places: Vec<u32> = tokens.iter().map(|(_, place)| *place).collect();
        let Some((last, _)) = tokens.pop() else {
            return;
        };
        let start = starting_with(&query.field, &last);
        let words = tokens.into_iter().map(|(token, _)| Word::Exact(token));
        let words = words.chain(start).collect();
        self.near(&query.field, words, &places, query.slop);
    }

    fn places(&mut self, query: &Places) {
        let last = query.places.len().saturating_sub(1);
        let (words, places): (_, Vec<u32>) = query
            .places
            .iter()
            .enumerate()
            .map(|(at, place)| {
                let words = place.words.iter();
                let words = if at == last && query.max_expansions.is_some() {
                    words
                        .filter_map(|word| starting_with(&query.field, word))
                        .collect()
                } else {
                    words.cloned().map(Word::Exact).collect()
                };
                (Word::Any(words), place.position)
            })
            .unzip();
        self.near(&query.field, words, &places, query.slop);
    }

    /// `words` at `places` of the query's text, which may be `slop` moves away from there.
    fn near(&mut self, field: &str, mut words: Vec<Word>, places: &[u32], slop: u32) {
        if words.len() == 1 {
            return words.drain(..).for_each(|word| self.word(field, word));
        }
        let (Some(first), Some(last)) = (places.first(), places.last()) else {
            return;
        };
        let size = |n: u32| usize::try_from(n).unwrap_or(usize::MAX);
        // The words left out of the query, such as stop words, may be anything.
        let left_out = (size(last - first) + 1).saturating_sub(places.len());
        self.add(
            field,
            Find::Phrase(Phrase {
                words,
                slop: size(slop).saturating_add(left_out),
                ordered: slop == 0,
            }),
        );
    }

    fn pattern(&mut self, query: &TermPattern) {
        if let Some(start) = runs::starting(self.mappings, query) {
            return self.collect(&start);
        }
        // One that does not parse marks nothing.
        if let Ok(matcher) = term_pattern::Matcher::new(&normalized::pattern(self.mappings, query))
        {
            self.word(&query.field, Word::Pattern(matcher));
        }
    }

    fn fuzzy(&mut self, query: &Fuzzy) {
        let rule = Rule::of(query);
        for (field, _) in &query.fields {
            let value = query.value_on(self.mappings, field);
            self.word(field, Word::Fuzzy(value, rule));
        }
    }
}

/// The words that start with `start`.
pub fn starting_with(field: &str, start: &str) -> Option<Word> {
    let matcher = term_pattern::Matcher::new(&TermPattern {
        kind: Kind::Prefix,
        field: field.to_owned(),
        value: start.to_owned(),
        case_insensitive: false,
        rewrite: None,
        boost: 1.0,
    });
    matcher.ok().map(Word::Pattern)
}
