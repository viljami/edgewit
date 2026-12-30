//! What a rule looks for in a field: the words of its text as the field's analyzer has them, and the words of the index
//! that its patterns stand for.

use std::{collections::BTreeSet, sync::Arc};

use tantivy::{Searcher, Term, schema::Field};

use super::{
    Filter, Like, Mode, Rule, Together,
    choice::Choice,
    source::{Alike, Relation, Side, Source, any, beside, combine, relate},
};
use crate::{
    analysis::Token,
    error::{ErrorKind, IndexError},
    fields,
    mapping::{
        FieldType, Mappings, TextField,
        words::{Lengths, STARTS},
    },
    painless::Definition,
    search::{
        fuzzy::terms::{From, Rule as Near, expand},
        limits::max_clauses,
        stacked::graph::Graph,
        term_pattern::{Kind, Matcher, TermPattern},
    },
    stop::Pace,
};

/// How many words a pattern may stand for when it does not say.
const MAX_EXPANSIONS: usize = 128;

type Built = Result<Source, IndexError>;

pub struct Builder<'a> {
    pub mappings: &'a Mappings,
    /// Where the words are that a pattern stands for; without it, a pattern stands for none.
    pub index: Option<(&'a Searcher, Field)>,
    /// Makes a script ready.
    pub script: &'a dyn Fn(&Definition) -> Result<Choice, IndexError>,
}

impl Builder<'_> {
    /// `rule` in the field at `path`.
    ///
    /// # Errors
    ///
    /// Those of [`Self::rule_in`].
    pub fn rule(&self, rule: &Rule, path: &str) -> Built {
        self.rule_in(rule, path, path)
    }

    /// `rule` read as the field at `path` reads a text, for the words of the field at `inside`. They differ for the
    /// filter of a rule with a `use_field`: OpenSearch reads it as that field, then looks in the query's.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for what makes no query, and its `illegal_state_exception` for a
    /// pattern that stands for too many words.
    fn rule_in(&self, rule: &Rule, path: &str, inside: &str) -> Built {
        match rule {
            Rule::Match {
                query,
                together,
                analyzer,
                use_field,
                filter,
            } => {
                let own = use_field.as_deref().unwrap_or(path);
                let field = self.text_field(own)?;
                // As in OpenSearch, one that the index does not have is the field's.
                let analyzer = analyzer
                    .as_ref()
                    .and_then(|name| self.mappings.analyzers.analyzer(name))
                    .unwrap_or_else(|| field.search_analyzer());
                analyzer.check(query)?;
                let source = words(&analyzer.analyze_query(query).0, *together)?;
                self.filtered(
                    fixed(use_field.as_ref(), source),
                    filter.as_deref(),
                    own,
                    inside,
                )
            }
            Rule::AnyOf { rules, filter } => {
                let source = any(self.rules(rules, path, inside)?);
                self.filtered(source, filter.as_deref(), path, inside)
            }
            Rule::AllOf {
                rules,
                together,
                filter,
            } => {
                let source = combine(self.rules(rules, path, inside)?, *together)?;
                self.filtered(source, filter.as_deref(), path, inside)
            }
            Rule::Like {
                like,
                text,
                analyzer,
                use_field,
            } => {
                let own = use_field.as_deref().unwrap_or(path);
                let inside = use_field.as_deref().unwrap_or(inside);
                let source = self.like(like, text, analyzer.as_deref(), (own, inside))?;
                Ok(fixed(use_field.as_ref(), source))
            }
        }
    }

    fn rules(&self, rules: &[Rule], path: &str, inside: &str) -> Result<Vec<Source>, IndexError> {
        let all = rules.iter().map(|rule| self.rule_in(rule, path, inside));
        all.collect()
    }

    /// The places of `source` that `filter`, on the field at `path`, lets through.
    fn filtered(&self, source: Source, filter: Option<&Filter>, path: &str, inside: &str) -> Built {
        let Some(filter) = filter else {
            return Ok(source);
        };
        let (relation, rule) = match filter {
            Filter::Lies { relation, rule } => (relation, rule),
            Filter::Script(definition) => {
                let choice = (self.script)(definition)?;
                return Ok(Source::Chosen(choice, Box::new(source)));
            }
        };
        let to = self.rule_in(rule, path, inside)?;
        let relation = match relation.as_str() {
            "containing" => Relation::Containing,
            "contained_by" => Relation::ContainedBy,
            "not_containing" => Relation::NotContaining,
            "not_contained_by" => Relation::NotContainedBy,
            "overlapping" => Relation::Overlapping,
            "not_overlapping" => Relation::NotOverlapping,
            "before" => return beside(Side::Before, &source, to),
            "after" => return beside(Side::After, &source, to),
            other => {
                let why = format!("Unknown filter type [{other}]");
                return Err(IndexError::illegal_argument(why));
            }
        };
        relate(relation, &source, &to)
    }

    /// The field at `path`, which must be `text` and have the positions of its words.
    fn text_field(&self, path: &str) -> Result<&TextField, IndexError> {
        match fields::lookup(self.mappings, path) {
            Some(FieldType::Text(text)) if text.typed.is_none() => {
                self.check_positions(path)?;
                Ok(text)
            }
            field => {
                // The type of a metadata field has its name.
                let name = match field {
                    Some(_) if fields::is_metadata(path) => path,
                    field => field.map_or("object", FieldType::name),
                };
                Err(IndexError::illegal_argument(format!(
                    "Can only use interval queries on text fields - not on [{path}] which is of type [{name}]"
                )))
            }
        }
    }

    fn check_positions(&self, path: &str) -> Result<(), IndexError> {
        let has = matches!(fields::lookup(self.mappings, path), Some(FieldType::Text(text)) if !text.match_only)
            && self.mappings.is_indexed(path)
            && self.mappings.has_positions(path);
        if has {
            return Ok(());
        }
        Err(IndexError::illegal_argument(format!(
            "Cannot create intervals over field [{path}] with no positions indexed"
        )))
    }

    /// The words of the field at `inside` that are `like` a text, read as the field at `path` does.
    fn like(
        &self,
        like: &Like,
        text: &str,
        analyzer: Option<&str>,
        (path, inside): (&str, &str),
    ) -> Built {
        if matches!(
            like,
            Like::Pattern {
                kind: Kind::Prefix,
                ..
            }
        ) {
            self.text_field(path)?;
        }
        self.check_positions(path)?;
        let Some(FieldType::Text(field)) = fields::lookup(self.mappings, path) else {
            return Ok(Source::Nothing);
        };
        let analyzer = match analyzer {
            None => field.search_analyzer(),
            Some(name) => match self.mappings.analyzers.analyzer(name) {
                Some(analyzer) => analyzer,
                None if matches!(
                    like,
                    Like::Pattern {
                        kind: Kind::Prefix,
                        ..
                    }
                ) =>
                {
                    field.search_analyzer()
                }
                None => {
                    let why = format!("[intervals] analyzer [{name}] not found");
                    return Err(IndexError::illegal_argument(why));
                }
            },
        };
        match like {
            Like::Pattern {
                kind,
                case_insensitive,
                max_expansions,
            } => {
                let value = match kind {
                    Kind::Regexp(_) => text.to_owned(),
                    _ => analyzer.normalize(text),
                };
                if *kind == Kind::Prefix
                    && let Some(lengths) = self.mappings.keeps_starts(path)
                    && value.len() <= lengths.max
                {
                    return self.by_starts(value, lengths, path);
                }
                let pattern = TermPattern {
                    kind: *kind,
                    field: inside.to_owned(),
                    value,
                    case_insensitive: *case_insensitive,
                    rewrite: None,
                    boost: 1.0,
                };
                self.pattern(&pattern, max_expansions.unwrap_or(MAX_EXPANSIONS))
            }
            Like::Fuzzy {
                fuzziness,
                prefix_length,
                transpositions,
            } => {
                let prefix_length = usize::try_from(*prefix_length).map_err(|_| {
                    IndexError::illegal_argument("prefixLength cannot be negative.")
                })?;
                let rule = Near {
                    max_edits: fuzziness.distance(text),
                    prefix_length,
                    transpositions: *transpositions,
                };
                let word = analyzer.normalize(text);
                let words = self.near(&word, rule, inside)?;
                let like = Alike::Near {
                    given: text.to_owned(),
                    word,
                    rule,
                };
                if words.len() > MAX_EXPANSIONS
                    && self.most_in_a_segment(&words, inside)? > MAX_EXPANSIONS
                {
                    return Err(too_many_words(&like, MAX_EXPANSIONS));
                }
                Ok(Source::Words { like, words })
            }
        }
    }

    /// The words that start with `start`, in a field whose index has the starts of its words of these `lengths`.
    fn by_starts(&self, start: String, lengths: Lengths, path: &str) -> Built {
        let starts = format!("{path}{STARTS}");
        let inside = |source| Source::Fixed(starts.clone(), Box::new(source));
        if start.len() >= lengths.min {
            return Ok(inside(Source::Word(start)));
        }
        let more = "?".repeat(lengths.min - start.len());
        let longer = TermPattern {
            kind: Kind::Wildcard,
            field: starts.clone(),
            value: format!("{start}{more}"),
            case_insensitive: false,
            rewrite: None,
            boost: 1.0,
        };
        let longer = self.pattern(&longer, MAX_EXPANSIONS)?;
        Ok(any(vec![inside(longer), Source::Word(start)]))
    }

    /// The words of its field that `pattern` stands for, `limit` in a segment at most.
    fn pattern(&self, pattern: &TermPattern, limit: usize) -> Built {
        if limit > max_clauses() {
            return Err(IndexError::illegal_argument(format!(
                "maxExpansions [{limit}] cannot be greater than BooleanQuery.getMaxClauseCount [{}]",
                max_clauses()
            )));
        }
        let matcher = Matcher::new(pattern).map_err(IndexError::illegal_argument)?;
        let like = Alike::Pattern {
            kind: pattern.kind,
            value: pattern.value.clone(),
            case_insensitive: pattern.case_insensitive,
        };
        let words = self.matching(&matcher, &pattern.field, limit, &like)?;
        Ok(Source::Words { like, words })
    }

    /// The words of the field at `path` that `matcher` takes, `limit` in a segment at most, for the pattern `shown`.
    fn matching(
        &self,
        matcher: &Matcher,
        path: &str,
        limit: usize,
        shown: &Alike,
    ) -> Result<Arc<[String]>, IndexError> {
        let Some((searcher, text)) = self.index else {
            return Ok(Arc::default());
        };
        let base = base(text, path);
        let mut start = base.clone();
        start.extend_from_slice(matcher.prefix().as_bytes());
        let mut found = BTreeSet::new();
        let mut pace = Pace::default();
        for reader in searcher.segment_readers() {
            let index = reader.inverted_index(text).map_err(io)?;
            let mut stream = index.terms().range().ge(&start).into_stream()?;
            let mut count = 0;
            while !pace.late() && stream.advance() && stream.key().starts_with(&start) {
                let Some(word) = std::str::from_utf8(&stream.key()[base.len()..]).ok() else {
                    continue;
                };
                if !matcher.matches(word) {
                    continue;
                }
                count += 1;
                if count > limit {
                    return Err(too_many_words(shown, limit));
                }
                if !found.contains(word) {
                    found.insert(word.to_owned());
                }
            }
        }
        Ok(found.into_iter().collect())
    }

    /// How many of `words` the segment has that has the most of them in the field at `path`.
    fn most_in_a_segment(&self, words: &[String], path: &str) -> Result<usize, IndexError> {
        let Some((searcher, text)) = self.index else {
            return Ok(0);
        };
        let base = base(text, path);
        let mut most = 0;
        for reader in searcher.segment_readers() {
            let index = reader.inverted_index(text).map_err(io)?;
            let mut count = 0;
            for word in words {
                let key = [&base, word.as_bytes()].concat();
                count += usize::from(
                    index
                        .terms()
                        .term_ord(key)
                        .map_err(|err| io(err.into()))?
                        .is_some(),
                );
            }
            most = most.max(count);
        }
        Ok(most)
    }

    /// The words of the field at `path` near `word`.
    fn near(&self, word: &str, rule: Near, path: &str) -> Result<Arc<[String]>, IndexError> {
        let Some((searcher, text)) = self.index else {
            return Ok(Arc::default());
        };
        let base = base(text, path);
        let found = expand(searcher, From::Terms(text, &base), word, rule, None).map_err(io)?;
        Ok(found.into_iter().map(|word| word.text).collect())
    }
}

/// What the words of the field at `path` have before them in the index.
fn base(text: Field, path: &str) -> Vec<u8> {
    let mut term = Term::from_field_json_path(text, path, true);
    term.append_type_and_str("");
    term.serialized_value_bytes().to_vec()
}

fn io(err: tantivy::TantivyError) -> IndexError {
    IndexError::from(std::io::Error::other(err))
}

fn too_many_words(shown: &Alike, limit: usize) -> IndexError {
    let why = format!("Automaton [{shown}] expanded to too many terms (limit {limit})");
    IndexError::of(ErrorKind::IllegalStateException, why)
}

fn fixed(field: Option<&String>, source: Source) -> Source {
    match field {
        Some(field) => Source::Fixed(field.clone(), Box::new(source)),
        None => source,
    }
}

/// The words of a text.
fn words(tokens: &[Token], together: Together) -> Built {
    if let [token] = tokens {
        // As in OpenSearch, whatever was left out before it.
        return Ok(Source::Word(token.text.clone()));
    }
    if tokens.iter().any(|token| token.length > 1) {
        return combine(paths(tokens)?, together);
    }
    let mut parts = Vec::new();
    // The position after the last word.
    let mut next = 0;
    for here in tokens.chunk_by(|a, b| a.position == b.position) {
        let words = here.iter().map(|token| Source::Word(token.text.clone()));
        let position = here[0].position;
        parts.push(after(any(words.collect()), position - next));
        next = position + 1;
    }
    combine(parts, together)
}

/// `source` after so many places that words were left out at.
fn after(source: Source, places: u32) -> Source {
    match i32::try_from(places).unwrap_or(i32::MAX) {
        0 => source,
        places => Source::Extended(Box::new(source), places, 0),
    }
}

/// The parts of a text of which some words span several places: where it has several ways, a phrase for each.
fn paths(tokens: &[Token]) -> Result<Vec<Source>, IndexError> {
    let graph = Graph::of(tokens);
    let phrase = Together {
        max_gaps: 0,
        mode: Mode::Ordered,
    };
    let words = |way: &[usize]| -> Vec<Source> {
        let words = way.iter().map(|&token| {
            let word = Source::Word(tokens[token].text.clone());
            after(word, graph.step(token).saturating_sub(1))
        });
        words.collect()
    };
    let mut parts = Vec::new();
    for (start, end) in graph.sections() {
        let ways = graph.ways(start, end, max_clauses().saturating_add(1));
        if ways.len() > max_clauses() {
            return Err(IndexError::illegal_argument(format!(
                "maxClauseCount is set to {}",
                max_clauses()
            )));
        }
        if graph.forks(start) {
            let ways = ways.iter().map(|way| combine(words(way), phrase));
            parts.push(any(ways.collect::<Result<_, _>>()?));
        } else {
            // As in OpenSearch, the first of the words that take the same way.
            parts.extend(ways.first().into_iter().flat_map(|way| words(way)));
        }
    }
    Ok(parts)
}
