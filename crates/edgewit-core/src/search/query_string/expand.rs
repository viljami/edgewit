//! A parsed `query_string` as the queries Edgewit already has, on one shard's fields.

use serde_json::Value;

use super::{
    QueryString,
    ast::with_boost,
    comparison,
    gone::Gone,
    syntax::{Node, Occur, Operator},
};
use crate::{
    analysis::Analyzer,
    fields,
    mapping::{FieldType, Mappings, TextField},
    ranges::Relation,
    search::{
        cross_fields,
        full_text::{Match, Operator as MatchOperator},
        fuzzy::{Fuzziness, Fuzzy, Letters},
        lucene_regex,
        multi_match::{self, MultiMatch, Type},
        phrase_prefix::MAX_EXPANSIONS,
        query::{Bool, Query, Range},
        runs,
        term_pattern::{Kind as PatternKind, TermPattern},
    },
};

/// Turns the clauses of `query` into queries on the fields of an index.
pub(super) struct Expander<'a> {
    pub mappings: &'a Mappings,
    pub query: &'a QueryString,
    /// Whether a query can run: a lenient query leaves out those that cannot.
    pub runs: &'a dyn Fn(&Query) -> bool,
}

impl Expander<'_> {
    fn fields(&self, field: Option<&str>) -> Vec<(String, f32)> {
        field.map_or_else(
            || self.query.fields.clone(),
            |field| vec![(field.to_owned(), 1.0)],
        )
    }

    /// The `bool` a list of clauses is, boosted by `boost`; `field` is the one a group is written after.
    ///
    /// # Errors
    ///
    /// Why a clause does not parse.
    pub fn group(
        &self,
        clauses: &[(Occur, Node)],
        field: Option<&str>,
        boost: f32,
    ) -> Result<Query, String> {
        let mut bool_query = Bool {
            boost,
            ..Bool::default()
        };
        for (occur, node) in clauses {
            let queries = match node {
                Node::Words { words }
                    if self.counts_words(field, &words.join(" "))
                        && self.comparison(field, &words.join(" "), 1.0).is_none() =>
                {
                    let gone = Gone::new(self);
                    words
                        .iter()
                        .enumerate()
                        .filter(|(_, word)| !gone.is_gone_word(field, word))
                        .map(|(at, word)| {
                            // Only the last word is the start of one.
                            let kind = match self.query.kind {
                                Type::BoolPrefix if at + 1 < words.len() => Type::MostFields,
                                kind => kind,
                            };
                            self.text(field, word, kind, self.query.phrase_slop, 1.0)
                        })
                        .collect()
                }
                _ => vec![self.node(node, field)?],
            };
            let is_bare = clauses.len() == 1
                && queries.len() == 1
                && (*occur == Occur::Alone || matches!(node, Node::Words { .. }));
            if is_bare && let Some(query) = queries.first() {
                return Ok(boosted(query.clone(), boost));
            }
            match occur {
                Occur::Must => bool_query.must.extend(queries),
                Occur::Should | Occur::Alone => bool_query.should.extend(queries),
                Occur::MustNot => bool_query.must_not.extend(queries),
            }
        }
        // A purely negative query matches everything but what it excludes, as OpenSearch makes it: with a
        // score of 1 in `simple_query_string`, and of 0 here.
        if bool_query.must.is_empty()
            && bool_query.should.is_empty()
            && !bool_query.must_not.is_empty()
        {
            let all = Query::MatchAll { boost: 1.0 };
            if self.query.simple.is_some() {
                bool_query.must.push(all);
            } else {
                bool_query.filter.push(all);
            }
        }
        Ok(Query::Bool(bool_query))
    }

    /// Whether each of neighbouring words is a clause that `minimum_should_match` counts, as Lucene has it on one
    /// text field, or on the like text fields of `cross_fields`; on others, or on a keyword, the words are one clause.
    /// A field whose analyzer leaves no words of `text` is not one of them.
    fn counts_words(&self, field: Option<&str>, text: &str) -> bool {
        if self.query.minimum_should_match.is_none() || self.query.kind.is_phrase() {
            return false;
        }
        let mut searched = self.weighted(field, |_| true);
        searched.retain(|(name, _)| match fields::lookup(self.mappings, name) {
            Some(FieldType::Text(kind)) => !self.analyzer(kind).analyze(text).is_empty(),
            _ => true,
        });
        match searched.as_slice() {
            [(name, _)] => {
                matches!(
                    fields::lookup(self.mappings, name),
                    Some(FieldType::Text(_))
                )
            }
            several => {
                let analyzer = self.query.analyzer.as_deref();
                self.query.kind == Type::CrossFields
                    && cross_fields::by_word(self.mappings, several, analyzer)
            }
        }
    }

    fn node(&self, node: &Node, inherited: Option<&str>) -> Result<Query, String> {
        if let Some(exists) = self.exists(node, inherited) {
            return Ok(exists);
        }
        Ok(match node {
            Node::Exists { boost, .. } => self.any(boost.unwrap_or(1.0)),
            Node::Group {
                field,
                clauses,
                boost,
            } => self.group(
                clauses,
                field.as_deref().or(inherited),
                boost.unwrap_or(1.0),
            )?,
            Node::Term { field, text, boost } => {
                let (field, boost) = (field.as_deref().or(inherited), boost.unwrap_or(1.0));
                let range = self.comparison(field, text, boost);
                range
                    .or_else(|| self.local_day(field, text, boost))
                    .unwrap_or_else(|| self.words(field, text, boost))
            }
            Node::Words { words } => {
                let text = words.join(" ");
                self.comparison(inherited, &text, 1.0)
                    .unwrap_or_else(|| self.words(inherited, &text, 1.0))
            }
            Node::Phrase {
                field,
                text,
                slop,
                boost,
            } => {
                let slop = (*slop).max(self.query.phrase_slop);
                let (field, boost) = (field.as_deref().or(inherited), boost.unwrap_or(1.0));
                let mut phrase = self.text(field, text, Type::Phrase, slop, boost);
                if let (Query::MultiMatch(phrase), Some(name)) =
                    (&mut phrase, &self.query.quote_analyzer)
                {
                    phrase.analyzer = Some(name.clone());
                }
                if let (Query::MultiMatch(phrase), None) = (&mut phrase, self.query.simple) {
                    // The type of the query says how its fields add up, not that a phrase is one of `phrase`.
                    phrase.tie_breaker = Some(self.query.tie_breaker());
                }
                phrase
            }
            Node::Pattern {
                field,
                pattern,
                boost,
            } => self.pattern(
                field.as_deref().or(inherited),
                pattern,
                boost.unwrap_or(1.0),
            )?,
            Node::Regex {
                field,
                pattern,
                boost,
            } => self.terms(
                field.as_deref().or(inherited),
                PatternKind::Regexp(lucene_regex::ALL),
                pattern,
                boost.unwrap_or(1.0),
            ),
            Node::Fuzzy {
                field,
                text,
                similarity,
                boost,
            } => self.fuzzy(
                field.as_deref().or(inherited),
                text,
                *similarity,
                boost.unwrap_or(1.0),
            ),
            Node::Range { field, .. } => self.range(node, field.as_deref().or(inherited)),
        })
    }

    fn words(&self, field: Option<&str>, text: &str, boost: f32) -> Query {
        let (kind, slop) = (self.query.kind, self.query.phrase_slop);
        self.text(field, text, kind, slop, boost)
    }

    /// `text` as the range it stands for (see [`comparison`]). As in OpenSearch, only with a field: one in the text or
    /// `default_field`, but not `fields` or those of `simple_query_string`.
    fn comparison(&self, field: Option<&str>, text: &str, boost: f32) -> Option<Query> {
        if self.query.simple.is_some() || (field.is_none() && self.query.listed) {
            return None;
        }
        let range = with_boost(comparison::range(text)?, boost);
        Some(self.range(&range, field))
    }

    /// Whether `text` stands for a range.
    pub fn is_comparison(&self, field: Option<&str>, text: &str) -> bool {
        self.comparison(field, text, 1.0).is_some()
    }

    /// A range, a [`Node::Range`], on each field it may reach.
    fn range(&self, node: &Node, field: Option<&str>) -> Query {
        let Node::Range {
            lower,
            upper,
            include_lower,
            include_upper,
            boost,
            ..
        } = node
        else {
            return super::nothing();
        };
        let boost = boost.unwrap_or(1.0);
        let ranges = self
            .weighted(field, |_| true)
            .into_iter()
            .map(|(name, weight)| {
                let is_text = || {
                    let field = fields::lookup(self.mappings, &name);
                    matches!(field, Some(FieldType::Text(_)))
                };
                if lower.is_none() && upper.is_none() && is_text() {
                    // Any word: a `range` without bounds finds an empty text too.
                    return Query::TermPattern(TermPattern {
                        kind: PatternKind::Wildcard,
                        field: name,
                        value: "*".to_owned(),
                        case_insensitive: false,
                        boost: boost * weight,
                    });
                }
                let lower = self.bound(&name, lower.as_deref());
                let upper = self.bound(&name, upper.as_deref());
                Query::Range(Range {
                    field: name,
                    gt: lower.clone().filter(|_| !include_lower),
                    gte: lower.clone().filter(|_| *include_lower),
                    lt: upper.clone().filter(|_| !include_upper),
                    lte: upper.clone().filter(|_| *include_upper),
                    format: None,
                    zone: self.query.zone.clone().unwrap_or_default(),
                    relation: Relation::default(),
                    boost: boost * weight,
                })
            })
            .collect();
        self.best_of(ranges)
    }

    /// A word on one date field as the range from its start to its end in the query's `time_zone`, if it has one.
    fn local_day(&self, field: Option<&str>, text: &str, boost: f32) -> Option<Query> {
        let zone = self.query.zone.clone()?;
        let [(name, weight)] = &self.fields(field)[..] else {
            return None;
        };
        let is_date = matches!(
            fields::lookup(self.mappings, name),
            Some(FieldType::Date(_) | FieldType::DateNanos(_))
        );
        if !is_date || (field.is_none() && self.query.listed) {
            return None;
        }
        let value = Some(Value::String(text.to_owned()));
        Some(self.best_of(vec![Query::Range(Range {
            field: name.clone(),
            gte: value.clone(),
            lte: value,
            zone,
            boost: boost * weight,
            ..Range::default()
        })]))
    }

    /// The analyzer the query names.
    fn named(&self) -> Option<Analyzer> {
        let name = self.query.analyzer.as_deref()?;
        self.mappings.analyzers.analyzer(name)
    }

    /// The analyzer that brings a pattern to the letters of the tokens of `field`: the query's, or the field's.
    fn analyzer(&self, field: &TextField) -> Analyzer {
        self.named().unwrap_or_else(|| field.search_analyzer())
    }

    /// A bound of a range of `field`, on text in the letters of its analyzer's tokens.
    fn bound(&self, field: &str, bound: Option<&str>) -> Option<Value> {
        let bound = bound?;
        Some(Value::String(match fields::lookup(self.mappings, field) {
            Some(FieldType::Text(text)) => self.analyzer(text).normalize(bound),
            _ => bound.to_owned(),
        }))
    }

    /// A term or a phrase: `match` on one field, `multi_match` on several.
    fn text(&self, field: Option<&str>, text: &str, kind: Type, slop: u32, boost: f32) -> Query {
        let fields = self.fields(field);
        let lenient = self.query.is_lenient();
        if let [(name, weight)] = &fields[..]
            && !name.contains('*')
            && matches!(kind, Type::BestFields | Type::MostFields)
        {
            return Query::Match(Match {
                operator: match self.query.default_operator {
                    Operator::Or => MatchOperator::Or,
                    Operator::And => MatchOperator::And,
                },
                analyzer: self.query.analyzer.clone(),
                lenient,
                long_synonyms: self.query.long_synonyms,
                boost: boost * weight,
                ..Match::new(name, Value::String(text.to_owned()))
            });
        }
        Query::MultiMatch(MultiMatch {
            query: Value::String(text.to_owned()),
            fields,
            kind,
            tie_breaker: self.query.tie_breaker,
            operator: match self.query.default_operator {
                Operator::Or => MatchOperator::Or,
                Operator::And => MatchOperator::And,
            },
            minimum_should_match: None,
            analyzer: self.query.analyzer.clone(),
            slop,
            zero_terms_all: false,
            lenient: Some(lenient),
            fuzzy: None,
            long_synonyms: self.query.long_synonyms,
            max_expansions: MAX_EXPANSIONS,
            boost,
        })
    }

    /// A wildcard pattern on each field it may reach.
    fn pattern(&self, field: Option<&str>, pattern: &str, boost: f32) -> Result<Query, String> {
        if !self.query.allow_leading_wildcard && pattern.starts_with(['*', '?']) {
            return Err("'*' or '?' not allowed as first character in WildcardQuery".to_owned());
        }
        Ok(self.terms(field, PatternKind::Wildcard, pattern, boost))
    }

    /// A wildcard pattern or a regular expression on each field it may reach; on text it is normalized by
    /// the query's analyzer, or the field's. A field that is neither `keyword` nor `text` fails the query, unless
    /// it is lenient.
    fn terms(&self, field: Option<&str>, kind: PatternKind, pattern: &str, boost: f32) -> Query {
        let patterns = self
            .weighted(field, |kind| {
                !matches!(kind, FieldType::GeoPoint | FieldType::GeoShape(_))
            })
            .into_iter()
            .map(|(name, weight)| {
                let value = match fields::lookup(self.mappings, &name) {
                    Some(FieldType::Text(text)) => normalize(&self.analyzer(text), kind, pattern),
                    _ => pattern.to_owned(),
                };
                let pattern = TermPattern {
                    kind,
                    value,
                    field: name,
                    case_insensitive: false,
                    boost: boost * weight,
                };
                let start = runs::open_ended(pattern.clone());
                let found = match self.query.simple {
                    Some(_) => runs::starting(self.mappings, &start),
                    None => runs::weighed(self.mappings, &start),
                };
                found.unwrap_or(Query::TermPattern(pattern))
            })
            .collect();
        self.best_of(patterns)
    }

    /// `term~` or `term~N` on each field it may reach, as one `dis_max`: within `N` edits (at most 2), or as far as
    /// `fuzziness` allows for a bare `~`. A field that is neither `keyword` nor `text` fails the query, unless it is
    /// lenient.
    fn fuzzy(&self, field: Option<&str>, text: &str, similarity: Option<f32>, boost: f32) -> Query {
        let mut options = self.query.fuzzy;
        if let Some(edits) = similarity {
            options.fuzziness = Fuzziness::Edits(edits);
        }
        Query::Fuzzy(Fuzzy {
            fields: self.weighted(field, |_| true),
            value: text.to_owned(),
            options,
            letters: self.named().map_or(Letters::Field, Letters::Of),
            lenient: self.query.is_lenient(),
            tie_breaker: self.query.tie_breaker(),
            boost,
        })
    }

    /// One query per field, combined as OpenSearch combines them: the best field's score, plus `tie_breaker` times the
    /// others'. A lenient query leaves out the fields that cannot hold the text; nothing matches when none is left.
    pub(super) fn best_of(&self, mut queries: Vec<Query>) -> Query {
        if self.query.is_lenient() {
            queries.retain(|query| (self.runs)(query));
        }
        match queries.len() {
            0 => super::nothing(),
            1 => queries.remove(0),
            _ => Query::DisMax {
                queries,
                tie_breaker: self.query.tie_breaker(),
                boost: 1.0,
            },
        }
    }

    /// The mapped fields `field` (or the default fields) reaches whose type `keep` accepts, with their boosts. A field
    /// named outright is kept whatever its type, so its own error shows.
    pub fn weighted(
        &self,
        field: Option<&str>,
        keep: impl Fn(&FieldType) -> bool,
    ) -> Vec<(String, f32)> {
        let fields = self.fields(field);
        let named = fields.len() == 1 && !fields[0].0.contains('*');
        multi_match::expand(self.mappings, &fields)
            .into_iter()
            .filter(|(name, _)| named || fields::lookup(self.mappings, name).is_some_and(&keep))
            .collect()
    }
}

/// `query` with its score times `boost`; a `bool` stays one.
fn boosted(query: Query, boost: f32) -> Query {
    match query {
        query if boost.to_bits() == 1.0_f32.to_bits() => query,
        Query::Bool(mut query) => {
            query.boost *= boost;
            Query::Bool(query)
        }
        query => Query::DisMax {
            queries: vec![query],
            tie_breaker: 0.0,
            boost,
        },
    }
}

/// `pattern` in the letters of `analyzer`'s tokens; a wildcard pattern piece by piece between its wildcards.
fn normalize(analyzer: &Analyzer, kind: PatternKind, pattern: &str) -> String {
    if kind != PatternKind::Wildcard {
        return analyzer.normalize(pattern);
    }
    pattern
        .split_inclusive(['*', '?'])
        .map(|piece| {
            let text = piece.trim_end_matches(['*', '?']);
            analyzer.normalize(text) + &piece[text.len()..]
        })
        .collect()
}
