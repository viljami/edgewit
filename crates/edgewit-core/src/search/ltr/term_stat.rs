//! `term_stat`: an expression over what the index knows of some words, for every document.

use std::sync::Arc;

use edgewit_ltr::expression::Expression;
use num_traits::AsPrimitive;
use tantivy::{
    DocId, DocSet, Score, SegmentReader, TERMINATED,
    query::{AllQuery, EnableScoring, Explanation, Query as TantivyQuery, Scorer, Weight},
};

use super::{
    Ltr, error,
    statistics::{Aggregate, count},
    text, texts, unknown,
    words::{Places, Word},
};
use crate::{
    error::IndexError,
    fields,
    json_tree::{Kind, Node},
    mapping::{FieldType, Seeks},
    search::{
        compile::{Compiled, Context},
        query::{self, object},
        uncreated,
    },
};

pub const NAME: &str = "term_stat";

#[derive(Debug, Clone, PartialEq)]
pub struct TermStat {
    expression: String,
    /// How the numbers of the words become one.
    aggregate: String,
    /// How the places of a word in a document do.
    of_positions: String,
    words: Vec<String>,
    fields: Vec<String>,
    analyzer: Option<String>,
}

impl TermStat {
    /// The fields that it reads.
    #[must_use]
    pub fn fields(&self) -> Vec<&str> {
        self.fields.iter().map(String::as_str).collect()
    }
}

/// Parses `{"expr": "df", "aggr": "max", "terms": ["rambo"], "fields": ["title"]}`.
pub(super) fn parse(body: &Node) -> Result<Ltr, IndexError> {
    let (mut expression, mut words, mut fields) = (None, None, vec!["*".to_owned()]);
    let (mut aggregate, mut of_positions, mut analyzer) = (None, None, None);
    for field in object(NAME, body)? {
        match (field.name.as_str(), &field.value.kind) {
            ("expr", _) => expression = Some(text(NAME, field)?),
            ("terms", _) => words = Some(texts(NAME, field)?),
            ("fields", _) => fields = texts(NAME, field)?,
            ("aggr", _) => aggregate = Some(text(NAME, field)?),
            ("pos_aggr" | "analyzer", Kind::Null) | ("_name", _) => {}
            ("pos_aggr", _) => of_positions = Some(text(NAME, field)?),
            ("analyzer", _) => analyzer = Some(text(NAME, field)?),
            // The numbers are not boosted.
            ("boost", _) => {
                query::boost(NAME, &field.value)?;
            }
            _ => return Err(unknown(NAME, field)),
        }
    }
    let missing =
        |name: &str| IndexError::parsing(format!("Field [{name}] is mandatory"), body.end);
    let usual = || "avg".to_owned();
    Ok(Ltr::TermStat(TermStat {
        words: words.ok_or_else(|| missing("terms"))?,
        expression: expression.ok_or_else(|| missing("expr"))?,
        aggregate: aggregate.unwrap_or_else(usual),
        of_positions: of_positions.unwrap_or_else(usual),
        fields,
        analyzer,
    }))
}

/// What a name in an expression stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Operand {
    Documents,
    Idf,
    Count,
    Positions,
    Occurrences,
    /// How many of the words a document has.
    Matches,
    /// How many words there are.
    Unique,
}

impl Operand {
    fn named(name: &str) -> Option<Self> {
        Some(match name {
            "df" => Self::Documents,
            "idf" => Self::Idf,
            "tf" => Self::Count,
            "tp" => Self::Positions,
            "ttf" => Self::Occurrences,
            "matches" => Self::Matches,
            "unique" => Self::Unique,
            _ => return None,
        })
    }
}

/// `query` on a shard.
pub(super) fn compile(ctx: &Context<'_>, query: &TermStat) -> Result<Compiled, IndexError> {
    let stat = Stat::on(ctx, query).map_err(|why| uncreated::by(ctx, why))?;
    Ok(Box::new(Stated(Arc::new(stat))))
}

/// [`TermStat`] on a shard.
#[derive(Debug)]
struct Stat {
    text: String,
    expression: Expression,
    operands: Vec<Operand>,
    aggregate: Aggregate,
    of_positions: Aggregate,
    words: Vec<Word>,
}

impl Stat {
    fn on(ctx: &Context<'_>, query: &TermStat) -> Result<Self, IndexError> {
        let expression = Expression::parse(&query.expression).map_err(error)?;
        let operands = expression.names().iter().map(|name| {
            Operand::named(name).ok_or_else(|| {
                let why = format!("[{NAME}] does not know [{name}] in the expression");
                IndexError::illegal_argument(why)
            })
        });
        let aggregate = |name: &str| {
            Aggregate::named(name).ok_or_else(|| {
                let why = format!("No enum constant AggrType.{}", name.to_uppercase());
                IndexError::illegal_argument(why)
            })
        };
        Ok(Self {
            operands: operands.collect::<Result<_, _>>()?,
            text: query.expression.clone(),
            aggregate: aggregate(&query.aggregate)?,
            of_positions: aggregate(&query.of_positions)?,
            words: words(
                ctx,
                (&query.fields, &query.words),
                query.analyzer.as_deref(),
            )?,
            expression,
        })
    }
}

/// The words of `texts` in each of the `fields`, each once. Without an analyzer that is `named`, those of the fields count.
pub(super) fn words(
    ctx: &Context<'_>,
    (fields, texts): (&[String], &[String]),
    named: Option<&str>,
) -> Result<Vec<Word>, IndexError> {
    let mut words = Vec::new();
    for path in fields {
        let none = || {
            let why = format!("No analyzer found for [{}]", named.unwrap_or("null"));
            IndexError::illegal_argument(why)
        };
        let analyzer = match (named, fields::lookup(ctx.mappings, path)) {
            (Some(name), _) => Some(ctx.mappings.analyzers.analyzer(name).ok_or_else(none)?),
            (None, Some(FieldType::Text(field))) => Some(field.analyzer_of(Seeks::Words)),
            (None, Some(_)) => None,
            (None, None) => return Err(none()),
        };
        for text in texts {
            let tokens = analyzer.as_ref().map_or_else(
                || vec![text.clone()],
                |analyzer| {
                    let tokens = analyzer.analyze(text).into_iter();
                    tokens.map(|token| token.text).collect()
                },
            );
            for token in tokens {
                let word = Word::new(ctx, path, &token);
                if !words.contains(&word) {
                    words.push(word);
                }
            }
        }
    }
    Ok(words)
}

#[derive(Debug, Clone)]
struct Stated(Arc<Stat>);

impl TantivyQuery for Stated {
    fn weight(&self, scoring: EnableScoring<'_>) -> tantivy::Result<Box<dyn Weight>> {
        if !scoring.is_scoring_enabled() {
            return AllQuery.weight(scoring);
        }
        Ok(Box::new(StatedWeight(Arc::clone(&self.0))))
    }
}

struct StatedWeight(Arc<Stat>);

impl Weight for StatedWeight {
    fn scorer(&self, reader: &SegmentReader, boost: Score) -> tantivy::Result<Box<dyn Scorer>> {
        let places = self.0.words.iter().map(|word| word.places(reader));
        Ok(Box::new(StatScorer {
            stat: Arc::clone(&self.0),
            places: places.collect::<tantivy::Result<_>>()?,
            all: AllQuery
                .weight(EnableScoring::disabled_from_schema(reader.schema()))?
                .scorer(reader, boost)?,
        }))
    }

    fn explain(&self, reader: &SegmentReader, doc: DocId) -> tantivy::Result<Explanation> {
        let mut scorer = self.scorer(reader, 1.0)?;
        if doc > 0 {
            scorer.seek(doc);
        }
        let shown = format!("weight({} in doc {doc})", self.0.text);
        Ok(Explanation::new_with_string(shown, scorer.score()))
    }
}

/// Every document, scored by the expression.
struct StatScorer {
    stat: Arc<Stat>,
    /// Where each word is, if it is in this segment.
    places: Vec<Option<Places>>,
    all: Box<dyn Scorer>,
}

impl DocSet for StatScorer {
    fn advance(&mut self) -> DocId {
        self.all.advance()
    }

    fn seek(&mut self, target: DocId) -> DocId {
        self.all.seek(target)
    }

    fn doc(&self) -> DocId {
        self.all.doc()
    }

    fn size_hint(&self) -> u32 {
        self.all.size_hint()
    }
}

/// What a document has of a word: how often, and where.
type Here = (f32, f32);

impl Scorer for StatScorer {
    fn score(&mut self) -> Score {
        let (stat, doc) = (&*self.stat, self.all.doc());
        if doc == TERMINATED {
            return 0.0;
        }
        let places = self.places.iter_mut();
        let here: Vec<Option<Here>> = places
            .map(|places| {
                let places = places.as_mut().filter(|places| places.doc() <= doc)?;
                let positions = places.is_at(doc).then(|| places.positions())?;
                Some((places.count(), stat.of_positions.of(&positions)))
            })
            .collect();
        let matches = count(here.iter().flatten().count());
        let numbers = stat.words.iter().zip(&here).map(|(word, here)| {
            let (often, places) = here.unwrap_or_default();
            let value = |place: usize| -> f64 {
                let value = match stat.operands[place] {
                    Operand::Documents => word.documents,
                    Operand::Idf => word.idf,
                    Operand::Occurrences => word.occurrences,
                    Operand::Count => often,
                    Operand::Positions => places,
                    Operand::Matches => matches,
                    Operand::Unique => count(stat.words.len()),
                };
                value.into()
            };
            AsPrimitive::<f32>::as_(stat.expression.value(value))
        });
        stat.aggregate.of(&numbers.collect::<Vec<_>>())
    }
}
