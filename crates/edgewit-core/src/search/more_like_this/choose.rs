//! Which words of what is liked tell it from other documents: those that are often in it and in few documents. The steps are
//! those of Lucene's `MoreLikeThis`, down to the order of words that tell as much, since it decides which of them are left
//! out.

use std::collections::{HashMap, HashSet};

use num_traits::AsPrimitive;

use super::{Limits, MoreLikeThis};
use crate::{
    error::IndexError,
    fields, java_hash,
    mapping::FieldType,
    search::{bm25::Stats, compile::Context, heap::Heap, query::Query, suggest::words::Words},
    similarity::{Held, Weighing},
};

/// Words and how often each is there, in the order they came.
#[derive(Debug, Default)]
pub struct Counted {
    words: Vec<(String, u64)>,
    at: HashMap<String, usize>,
}

impl Counted {
    pub fn add(&mut self, word: String, times: u64) {
        if let Some(&at) = self.at.get(&word) {
            self.words[at].1 += times;
        } else {
            self.at.insert(word.clone(), self.words.len());
            self.words.push((word, times));
        }
    }
}

/// The words that are not chosen, however well they tell.
pub struct Skipped<'a> {
    stop_words: &'a [String],
    limits: Limits,
    /// Those of what is not liked, by field.
    unlike: HashMap<String, HashSet<String>>,
}

impl<'a> Skipped<'a> {
    pub fn new(stop_words: &'a [String], limits: Limits) -> Self {
        Self {
            stop_words,
            limits,
            unlike: HashMap::new(),
        }
    }

    pub fn add(&mut self, field: &str, words: impl IntoIterator<Item = String>) {
        self.unlike
            .entry(field.to_owned())
            .or_default()
            .extend(words);
    }

    pub fn has(&self, field: &str, word: &str) -> bool {
        let Limits {
            min_length,
            max_length,
            ..
        } = self.limits;
        let length: i32 = word.encode_utf16().count().try_into().unwrap_or(i32::MAX);
        let is_too_long = max_length > 0 && length > max_length;
        length < min_length
            || is_too_long
            || self.stop_words.iter().any(|stop| stop == word)
            || self
                .unlike
                .get(field)
                .is_some_and(|words| words.contains(word))
    }
}

/// A field of a shard.
struct Searched<'a> {
    name: &'a str,
    words: Option<Words<'a>>,
    /// What its mapping multiplies the scores of a `term` by, which does not count here.
    boost: f32,
    /// How a word weighs in a field that has each once in a document, where a `term` scores a constant.
    once: Option<Weighing>,
}

impl Searched<'_> {
    /// The clause for `word`, which `documents` have.
    fn clause(&self, word: String, documents: u64, boost: f32) -> Result<Query, IndexError> {
        let clause = |boost: f32| Query::Term {
            field: self.name.to_owned(),
            value: word.into(),
            boost,
        };
        let (Some(weighing), Some(words)) = (&self.once, &self.words) else {
            return Ok(clause(boost / self.boost));
        };
        let occurrences = words.occurrences()?;
        let stats = Stats {
            weighing: weighing.clone(),
            doc_count: words.documents_with_any,
            sum_total_term_freq: occurrences,
            sum_doc_freq: occurrences,
        };
        // Lucene's `BM25Scorer.score` for a word that is there once, in a field without `norms`.
        Ok(Query::ConstantScore {
            filter: Box::new(clause(1.0)),
            boost: stats.once(Held::once(documents), boost),
        })
    }
}

/// The fields of a shard that words are looked for in.
pub struct Shard<'a> {
    fields: Vec<Searched<'a>>,
    documents: u64,
}

impl<'a> Shard<'a> {
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn of(ctx: &Context<'a>, fields: &'a [String]) -> Result<Self, IndexError> {
        let mappings = ctx.mappings;
        let whole = Context {
            searcher: ctx.nesting.counted().unwrap_or(ctx.searcher),
            ..*ctx
        };
        let searched = fields.iter().map(|field| {
            let is_once = fields::is_match_only(mappings, field)
                || matches!(fields::lookup(mappings, field), Some(FieldType::Keyword));
            Ok(Searched {
                name: field,
                words: Words::of(&whole, field)?,
                boost: mappings.boost(field),
                once: is_once.then(|| mappings.weighing(field)),
            })
        });
        Ok(Self {
            fields: searched.collect::<Result<_, IndexError>>()?,
            documents: whole.searcher.num_docs(),
        })
    }

    /// How many documents have `word` in the first field.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn documents_with(&self, word: &str) -> Result<u64, IndexError> {
        Ok(self.most(word)?.1)
    }

    /// The clause for `word` in the first field, which `documents` have.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn clause(&self, word: String, documents: u64) -> Result<Query, IndexError> {
        let mut fields = self.fields.iter();
        let clause = fields
            .next()
            .map(|field| field.clause(word, documents, 1.0));
        clause.unwrap_or(Ok(Query::MatchNone))
    }

    /// The field that has `word` in the most documents, and how many those are.
    fn most(&self, word: &str) -> Result<(usize, u64), IndexError> {
        let mut most = (0, 0);
        for (at, field) in self.fields.iter().enumerate() {
            let documents = match &field.words {
                Some(words) => words.documents_with(word)?,
                None => 0,
            };
            if documents > most.1 {
                most = (at, documents);
            }
        }
        Ok(most)
    }
}

/// A clause for each of the words of `counted` that `query` chooses, the least telling first.
///
/// # Errors
///
/// Any tantivy failure.
pub fn choose(
    shard: &Shard<'_>,
    counted: Counted,
    query: &MoreLikeThis,
) -> Result<Vec<Query>, IndexError> {
    let Limits {
        words: most,
        min_in_like,
        min_documents,
        max_documents,
        ..
    } = query.limits;
    let mut words = counted.words;
    java_hash::in_map_order(&mut words, |(word, _)| word);
    let most = most.min(words.len());
    let mut best: Heap<f32, (String, (usize, u64))> = Heap::default();
    for (word, times) in words {
        if times < at_least(min_in_like) {
            continue;
        }
        let (field, documents) = shard.most(&word)?;
        let is_common = u64::try_from(max_documents).map_or(true, |most| documents > most);
        if documents == 0 || documents < at_least(min_documents) || is_common {
            continue;
        }
        let telling = AsPrimitive::<f32>::as_(times) * rarity(documents, shard.documents);
        if best.entries().len() < most {
            best.add(telling, (word, (field, documents)));
        } else if best.first().is_some_and(|(least, _)| *least < telling) {
            best.replace_first((telling, (word, (field, documents))));
        }
    }

    let mut clauses = Vec::with_capacity(most);
    let mut least = None;
    while let Some((telling, (word, (field, documents)))) = best.pop() {
        let least = *least.get_or_insert(telling);
        let boost = if query.boost_terms == 0.0 {
            1.0
        } else {
            query.boost_terms * telling / least
        };
        if boost.is_sign_negative() {
            return Err(IndexError::illegal_argument(format!(
                "boost must be a positive float, got {}",
                crate::search::describe::java_float(boost)
            )));
        }
        clauses.push(shard.fields[field].clause(word, documents, boost)?);
    }
    Ok(clauses)
}

fn at_least(limit: i32) -> u64 {
    u64::try_from(limit).unwrap_or(0)
}

/// Lucene's `ClassicSimilarity.idf`.
fn rarity(with_word: u64, documents: u64) -> f32 {
    let [with_word, documents]: [f64; 2] = [with_word, documents].map(AsPrimitive::as_);
    (((documents + 1.0) / (with_word + 1.0)).ln() + 1.0).as_()
}
