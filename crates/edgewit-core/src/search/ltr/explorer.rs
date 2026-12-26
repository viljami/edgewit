//! `match_explorer`: what the index knows of the words of a query, as one number.

use tantivy::{
    DocId, DocSet, Score, SegmentReader, TERMINATED,
    query::{
        AllQuery, ConstScoreQuery, EnableScoring, Explanation, Query as TantivyQuery, Scorer,
        Weight,
    },
};

use super::{
    Ltr, mandatory,
    statistics::{Aggregate, count},
    text, unfit, unknown,
    words::{Places, Word},
};
use crate::{
    error::IndexError,
    json_tree::{Kind, Node},
    search::{
        compile::{self, Compiled, Context},
        highlight::terms::{self, Word as Matched},
        query::{self, Query, object},
    },
};

pub const NAME: &str = "match_explorer";

/// The type that counts the words.
const UNIQUE: &str = "unique_terms_count";

#[derive(Debug, Clone, PartialEq)]
pub struct Explorer {
    pub query: Query,
    /// What it asks, such as `sum_raw_tf`.
    pub kind: String,
}

/// What it tells of the words, and how that becomes one number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asked {
    /// How many there are.
    Unique,
    /// How rare each is.
    Idf(Aggregate),
    /// How many documents have each.
    Documents(Aggregate),
    /// How often all documents have each.
    Occurrences(Aggregate),
    /// How often a document has each.
    Count(Aggregate),
    /// Where a document has each.
    Positions(Aggregate),
}

impl Asked {
    fn named(name: &str) -> Option<Self> {
        if name == UNIQUE {
            return Some(Self::Unique);
        }
        let (aggregate, what) = name.split_once('_')?;
        let is_position = what == "raw_tp";
        let aggregate = match (aggregate, is_position) {
            ("sum", false) => Aggregate::Sum,
            ("mean", false) | ("avg", true) => Aggregate::Mean,
            ("max", _) => Aggregate::Max,
            ("min", _) => Aggregate::Min,
            ("stddev", false) => Aggregate::Deviation,
            _ => return None,
        };
        Some(match what {
            "classic_idf" => Self::Idf(aggregate),
            "raw_df" => Self::Documents(aggregate),
            "raw_ttf" => Self::Occurrences(aggregate),
            "raw_tf" => Self::Count(aggregate),
            "raw_tp" => Self::Positions(aggregate),
            _ => return None,
        })
    }

    /// What it is for every document; `None` when that depends on the document.
    fn everywhere(self, words: &[Word]) -> Option<f32> {
        let of = |aggregate: Aggregate, value: fn(&Word) -> f32| {
            Some(aggregate.of(&words.iter().map(value).collect::<Vec<_>>()))
        };
        match self {
            Self::Unique => Some(count(words.len())),
            Self::Idf(aggregate) => of(aggregate, |word| word.idf),
            Self::Documents(aggregate) => of(aggregate, |word| word.documents),
            Self::Occurrences(aggregate) => of(aggregate, |word| word.occurrences),
            Self::Count(_) | Self::Positions(_) => None,
        }
    }
}

/// Parses `{"query": {"match": {…}}, "type": "sum_raw_tf"}`.
pub(super) fn parse(body: &Node) -> Result<Ltr, IndexError> {
    let (mut query, mut kind) = (None, None);
    for field in object(NAME, body)? {
        match (field.name.as_str(), &field.value.kind) {
            ("query", Kind::Object(_)) => query = Some(query::parse(&field.value)?),
            ("query", _) => return Err(unfit(NAME, field)),
            ("type", _) => kind = Some(text(NAME, field)?),
            // The numbers are not boosted.
            ("boost", _) => {
                query::boost(NAME, &field.value)?;
            }
            ("_name", _) => {}
            _ => return Err(unknown(NAME, field)),
        }
    }
    Ok(Ltr::Explorer(Explorer {
        query: query.ok_or_else(|| mandatory(body, "query"))?,
        kind: kind.ok_or_else(|| mandatory(body, "type"))?,
    }))
}

/// `explorer` on a shard.
pub(super) fn compile(ctx: &Context<'_>, explorer: &Explorer) -> Result<Compiled, IndexError> {
    let Some(asked) = Asked::named(&explorer.kind) else {
        let why = format!("Unknown ExplorerQuery type [{}]", explorer.kind);
        return Err(IndexError::illegal_argument(why));
    };
    let words = words(ctx, &explorer.query);
    Ok(Box::new(Explored {
        everywhere: asked.everywhere(&words),
        asked,
        words,
        kind: explorer.kind.clone(),
        query: compile::compile(&explorer.query, &ctx.unscored())?,
    }))
}

/// The words that `query` looks for, each once.
fn words(ctx: &Context<'_>, query: &Query) -> Vec<Word> {
    let mut words = Vec::new();
    for matcher in terms::of(query, ctx.mappings) {
        for word in matcher.words() {
            word.each(&mut |word| {
                if let Matched::Exact(text) = word {
                    let word = Word::new(ctx, &matcher.field, text);
                    if !words.contains(&word) {
                        words.push(word);
                    }
                }
            });
        }
    }
    words
}

/// [`Explorer`] on a shard.
#[derive(Debug)]
struct Explored {
    words: Vec<Word>,
    asked: Asked,
    /// The number of every document, if it is the same.
    everywhere: Option<f32>,
    kind: String,
    /// What it finds when nobody wants scores.
    query: Compiled,
}

impl Clone for Explored {
    fn clone(&self) -> Self {
        Self {
            words: self.words.clone(),
            asked: self.asked,
            everywhere: self.everywhere,
            kind: self.kind.clone(),
            query: self.query.box_clone(),
        }
    }
}

impl TantivyQuery for Explored {
    fn weight(&self, scoring: EnableScoring<'_>) -> tantivy::Result<Box<dyn Weight>> {
        if !scoring.is_scoring_enabled() {
            return self.query.weight(scoring);
        }
        let everywhere = self
            .everywhere
            .map(|number| ConstScoreQuery::new(Box::new(AllQuery), number).weight(scoring));
        Ok(Box::new(ExploredWeight {
            words: self.words.clone(),
            asked: self.asked,
            everywhere: everywhere.transpose()?,
            kind: self.kind.clone(),
        }))
    }
}

struct ExploredWeight {
    words: Vec<Word>,
    asked: Asked,
    everywhere: Option<Box<dyn Weight>>,
    kind: String,
}

impl Weight for ExploredWeight {
    fn scorer(&self, reader: &SegmentReader, _boost: Score) -> tantivy::Result<Box<dyn Scorer>> {
        if let Some(everywhere) = &self.everywhere {
            return everywhere.scorer(reader, 1.0);
        }
        let mut places = Vec::new();
        for word in &self.words {
            places.extend(word.places(reader)?);
        }
        let mut scorer = Counted {
            places,
            asked: self.asked,
            doc: 0,
        };
        scorer.seek(0);
        Ok(Box::new(scorer))
    }

    fn explain(&self, reader: &SegmentReader, doc: DocId) -> tantivy::Result<Explanation> {
        let mut scorer = self.scorer(reader, 1.0)?;
        if scorer.doc() > doc || scorer.seek(doc) != doc {
            let why = format!("document {doc} does not match");
            return Err(tantivy::TantivyError::InvalidArgument(why));
        }
        let shown = format!("Stat Score: {}", self.kind);
        Ok(Explanation::new_with_string(shown, scorer.score()))
    }
}

/// The documents that have any of the words, scored by what they have of them.
struct Counted {
    places: Vec<Places>,
    asked: Asked,
    doc: DocId,
}

impl DocSet for Counted {
    fn advance(&mut self) -> DocId {
        if self.doc == TERMINATED {
            return TERMINATED;
        }
        self.seek(self.doc + 1)
    }

    fn seek(&mut self, target: DocId) -> DocId {
        for places in &mut self.places {
            places.is_at(target);
        }
        let docs = self.places.iter().map(Places::doc);
        self.doc = docs.min().unwrap_or(TERMINATED);
        self.doc
    }

    fn doc(&self) -> DocId {
        self.doc
    }

    fn size_hint(&self) -> u32 {
        0
    }
}

impl Scorer for Counted {
    fn score(&mut self) -> Score {
        let doc = self.doc;
        let here = self.places.iter_mut().filter(|places| places.doc() == doc);
        let (aggregate, numbers): (_, Vec<f32>) = match self.asked {
            Asked::Positions(aggregate) => {
                let of_words = here.map(|places| aggregate.of(&places.positions()));
                (aggregate, of_words.collect())
            }
            Asked::Count(aggregate) => (aggregate, here.map(|places| places.count()).collect()),
            _ => return 0.0,
        };
        aggregate.of(&numbers)
    }
}
