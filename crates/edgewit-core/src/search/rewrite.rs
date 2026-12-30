//! `rewrite` (ADR 0252): how the terms that a `prefix`, `wildcard`, `regexp` or `fuzzy` query finds are scored, as Lucene's
//! methods of the same names do it: each document the boost alone, or a term query for each term, of all of them or of the
//! best `N`.
//! <https://docs.opensearch.org/3.10/query-dsl/rewrite-parameter/>

use tantivy::{Searcher, TantivyError, Term, query::EmptyQuery, schema::Field};

use super::{
    bm25::{Clause, Stats, TextQuery},
    compile::{Compiled, Context, shard_error},
    fuzzy::keyword::{self, KeywordTerms},
    limits,
    statistics::Key,
    text::{doc_freq, held_by, stats_of},
};
use crate::{
    error::IndexError,
    fields,
    similarity::{Formula, Held},
};

/// A `rewrite` method.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    /// `constant_score`: every document scores the boost.
    Constant,
    /// `constant_score_blended`, which is the same but for `search_as_you_type`, whose starts of words score as terms.
    ConstantBlended,
    /// `constant_score_boolean`: the same, for as many terms as a `bool` may hold.
    ConstantBoolean,
    /// `scoring_boolean`: every term scores with its own document frequency, of as many as a `bool` may hold.
    Boolean,
    /// `top_terms_N`: as `scoring_boolean`, with the best `N` terms.
    Top(u32),
    /// `top_terms_boost_N`: each of the best `N` terms scores its boost.
    TopBoost(u32),
    /// `top_terms_blended_freqs_N`: the best `N` terms score with the largest document frequency among them.
    TopBlended(u32),
}

impl Method {
    /// Reads the name of a method.
    ///
    /// # Errors
    ///
    /// OpenSearch's reason for a name that it does not have, or a number of terms that is none.
    pub fn parse(name: &str) -> Result<Self, String> {
        let unknown = || format!("Failed to parse rewrite_method [{name}]");
        match name {
            "constant_score" => return Ok(Self::Constant),
            "constant_score_blended" => return Ok(Self::ConstantBlended),
            "constant_score_boolean" => return Ok(Self::ConstantBoolean),
            "scoring_boolean" => return Ok(Self::Boolean),
            _ => {}
        }
        let digits = name
            .find(|c: char| c.is_ascii_digit())
            .ok_or_else(unknown)?;
        let (method, digits) = name.split_at(digits);
        let size = digits
            .parse::<i32>()
            .ok()
            .and_then(|size| u32::try_from(size).ok())
            .ok_or_else(|| format!("For input string: \"{digits}\""))?;
        match method {
            "top_terms_" => Ok(Self::Top(size)),
            "top_terms_boost_" => Ok(Self::TopBoost(size)),
            "top_terms_blended_freqs_" => Ok(Self::TopBlended(size)),
            _ => Err(unknown()),
        }
    }

    /// Whether it scores every document the same.
    #[must_use]
    pub fn is_constant(self) -> bool {
        matches!(
            self,
            Self::Constant | Self::ConstantBlended | Self::ConstantBoolean
        )
    }

    /// How many of the best terms it keeps, at most as many as a `bool` may hold; `None` for all of them.
    #[must_use]
    pub fn best(self) -> Option<usize> {
        match self {
            Self::Constant | Self::ConstantBlended | Self::ConstantBoolean | Self::Boolean => None,
            Self::Top(size) | Self::TopBoost(size) | Self::TopBlended(size) => {
                let size = usize::try_from(size).unwrap_or(usize::MAX);
                Some(size.min(limits::max_clauses()))
            }
        }
    }

    /// How many terms to look for: the best ones, or one more than there may be; `None` for a method that takes any number.
    #[must_use]
    pub fn sought(self) -> Option<usize> {
        match self {
            Self::Constant | Self::ConstantBlended => None,
            Self::ConstantBoolean | Self::Boolean => Some(limits::max_clauses().saturating_add(1)),
            Self::Top(_) | Self::TopBoost(_) | Self::TopBlended(_) => self.best(),
        }
    }

    /// Refuses more terms than a `bool` may hold, where each is a clause of one.
    ///
    /// # Errors
    ///
    /// Lucene's `too_many_clauses`.
    pub fn check(self, terms: usize) -> Result<(), IndexError> {
        match self {
            Self::ConstantBoolean | Self::Boolean => limits::check_bool(terms),
            _ => Ok(()),
        }
    }
}

/// The documents with any of `terms`, each term with its boost, of the field at `path` that `field` holds, scored as
/// `method` says.
///
/// # Errors
///
/// Any tantivy failure.
pub fn scored(
    ctx: &Context<'_>,
    (field, path): (Field, &str),
    terms: Vec<(Term, f32)>,
    method: Method,
) -> Result<Compiled, IndexError> {
    if terms.is_empty() {
        return Ok(Box::new(EmptyQuery));
    }
    let is_text = field == ctx.schema.text && !fields::is_match_only(ctx.mappings, path);
    let mut stats = if is_text {
        stats_of(ctx, path)
    } else {
        once_stats(ctx, field, path).map_err(|error| shard_error(ctx, error.to_string()))?
    };
    if let Method::TopBoost(_) = method {
        stats.weighing.formula = Formula::Boost;
    }
    let held = |term: &Term| {
        if is_text {
            held_by(ctx, path, &stats.weighing, term)
        } else {
            Held::once(doc_freq(ctx, term))
        }
    };
    let mut held: Vec<Held> = terms.iter().map(|(term, _)| held(term)).collect();
    if let Method::TopBlended(_) = method {
        // Lucene's `BlendedTermQuery`.
        let documents = held.iter().map(|term| term.documents).max().unwrap_or(0);
        let occurrences = held.iter().map(|term| term.occurrences).sum();
        held.fill(Held {
            documents,
            occurrences,
        });
    }
    let terms = terms.into_iter().zip(held);
    if !is_text {
        let terms = terms.map(|((term, boost), held)| (term, stats.once(held, boost)));
        return Ok(Box::new(KeywordTerms {
            field,
            terms: terms.collect(),
        }));
    }
    let clauses = terms.map(|((term, boost), held)| Clause {
        others: Vec::new(),
        terms: vec![(term, 0)],
        boost,
        idf: stats.idf(held.documents),
        held: vec![held],
        slop: 0,
    });
    Ok(Box::new(TextQuery {
        field,
        path: path.to_owned(),
        clauses: clauses.collect(),
        minimum: 1,
        boost: 1.0,
        stats,
    }))
}

/// The statistics of a path whose index counts each word of a document once, a keyword's or a `match_only_text`'s: this
/// shard's, or with `dfs_query_then_fetch` every shard's summed.
fn once_stats(ctx: &Context<'_>, field: Field, path: &str) -> tantivy::Result<Stats> {
    let mut base = Term::from_field_json_path(field, path, true);
    base.append_type_and_str("");
    let base = base.serialized_value_bytes();
    let read = |searcher: &Searcher| {
        let mut stats = keyword::stats(searcher, field, base, path)?;
        if field == ctx.schema.text {
            stats.doc_count = Stats::collect(searcher, path).doc_count;
        }
        Ok::<_, TantivyError>([stats.doc_count, stats.sum_total_term_freq, 0])
    };
    let [doc_count, sum_total_term_freq, _] =
        ctx.counted(|| Key::Keyword(path.to_owned()), read)?;
    Ok(Stats {
        weighing: ctx.mappings.weighing(path),
        doc_count,
        sum_total_term_freq,
        sum_doc_freq: sum_total_term_freq,
    })
}

#[cfg(test)]
mod tests;
