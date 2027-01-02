//! A [`TextQuery`]'s explanation of one document's score, as Lucene's `BM25Similarity.explain` gives it for
//! `_explain` (ADR 0045): each matching clause's weight, from its boost, idf and tf, summed when several match.

use tantivy::{DocId, SegmentReader, query::Explanation};

use crate::{
    search::{
        describe::{java_float, places as describe},
        spans::part::Part,
    },
    similarity::{Formula, Held, Length, Terms, whole},
};

use super::{Clause, Stats, TextQuery, byte4_to_int, int_to_byte4, spans::Placed, u32_f32};

/// What Lucene calls the way that one field is scored.
pub(super) const PER_FIELD: &str = " [PerFieldSimilarity]";

/// A clause's score in a document, and what it comes from.
pub(super) struct Scored<'a> {
    /// The clause as Lucene shows it.
    pub shown: &'a str,
    /// What Lucene calls the way it is scored: ` [PerFieldSimilarity]`, or nothing for several fields as one.
    pub similarity: &'a str,
    pub doc: DocId,
    pub score: f32,
    pub boost: f32,
    pub idf: f32,
    pub held: &'a [Held],
    /// Whether the idf is the sum of those of several terms.
    pub is_sum: bool,
    pub freq: f32,
    /// What Lucene calls the frequency; empty for that of one term, which it describes.
    pub freq_name: &'a str,
    /// The document's length as the index has it.
    pub length: u8,
}

impl Scored<'_> {
    fn explain_freq(&self) -> Explanation {
        let freq = self.freq;
        if self.freq_name.is_empty() {
            return Explanation::new("freq, occurrences of term within document", freq);
        }
        let shown = format!("{}={}", self.freq_name, java_float(freq));
        Explanation::new_with_string(shown, freq)
    }
}

impl Stats {
    /// `weight(field:term in doc) [PerFieldSimilarity], result of:` for one clause.
    pub(super) fn explain(&self, clause: &Scored<'_>) -> Explanation {
        let mut weight = Explanation::new_with_string(
            format!(
                "weight({} in {}){}, result of:",
                clause.shown, clause.doc, clause.similarity
            ),
            clause.score,
        );
        if let Some(terms) = Terms::of(self, clause.held, clause.boost) {
            weight.add_detail(terms.explain(&clause.explain_freq(), clause.length));
            return weight;
        }
        if self.weighing.formula == Formula::Boost {
            let mut score = Explanation::new("score(BooleanWeight), computed from:", clause.score);
            score.add_const("boost, query boost", clause.boost);
            weight.add_detail(score);
            return weight;
        }
        let mut score = Explanation::new_with_string(
            format!(
                "score(freq={}), computed as boost * idf * tf from:",
                java_float(clause.freq)
            ),
            clause.score,
        );
        let boost = self.boost(clause.boost);
        if boost.to_bits() != 1.0_f32.to_bits() {
            score.add_const("boost", boost);
        }
        score.add_detail(self.explain_idf(clause));
        score.add_detail(self.explain_tf(clause));
        weight.add_detail(score);
        weight
    }

    fn explain_idf(&self, clause: &Scored<'_>) -> Explanation {
        let mut terms = clause.held.iter().map(|term| {
            let mut idf = Explanation::new(
                "idf, computed as log(1 + (N - n + 0.5) / (n + 0.5)) from:",
                self.idf(term.documents),
            );
            idf.add_detail(whole(
                "n, number of documents containing term",
                term.documents,
            ));
            idf.add_detail(whole(
                "N, total number of documents with field",
                self.doc_count,
            ));
            idf
        });
        if !clause.is_sum
            && let Some(one) = terms.next()
        {
            return one;
        }
        let mut sum = Explanation::new("idf, sum of:", clause.idf);
        for idf in terms {
            sum.add_detail(idf);
        }
        sum
    }

    fn explain_tf(&self, clause: &Scored<'_>) -> Explanation {
        let length = match self.weighing.length {
            Length::Places | Length::Words => byte4_to_int(clause.length),
            Length::One => 1,
        };
        let (k1, b) = self.weighing.formula.bm25().unwrap_or_default();
        let (freq, dl) = (clause.freq, u32_f32(length));
        let avgdl = self.avgdl();
        let inverse = self.norm_inverse(length);
        let mut tf = Explanation::new(
            "tf, computed as freq / (freq + k1 * (1 - b + b * dl / avgdl)) from:",
            1.0 - 1.0 / (1.0 + freq * inverse),
        );
        tf.add_detail(clause.explain_freq());
        tf.add_const("k1, term saturation parameter", k1);
        tf.add_const("b, length normalization parameter", b);
        // Longer ones are kept with 4 significant bits.
        let is_exact = length < 40;
        tf.add_const(
            if is_exact {
                "dl, length of field"
            } else {
                "dl, length of field (approximate)"
            },
            dl,
        );
        tf.add_const("avgdl, average length of field", avgdl);
        tf
    }
}

/// `clause` in the field `path`, as Lucene shows it.
fn shown(path: &str, clause: &Clause) -> String {
    let words = |at: usize| -> Vec<&str> { clause.terms_at(at).map(word).collect() };
    match clause.terms.as_slice() {
        [_] => describe::any_word(path, &words(0)),
        places => {
            let places = places.iter().enumerate();
            let places: Vec<(Vec<&str>, u32)> = places
                .map(|(at, (_, position))| (words(at), *position))
                .collect();
            describe::phrase(path, &places, clause.slop)
        }
    }
}

/// `part`, as Lucene shows it.
pub(super) fn shown_part(part: &Part<Placed>) -> String {
    let all = |parts: &[Part<Placed>]| parts.iter().map(shown_part).collect::<Vec<_>>();
    let two = |parts: &[Part<Placed>; 2]| [shown_part(&parts[0]), shown_part(&parts[1])];
    match part {
        Part::Word(placed) => format!("{}:{}", placed.path, word(&placed.term)),
        Part::Near {
            parts,
            slop,
            in_order,
        } => describe::near(&all(parts), *slop, *in_order),
        Part::Any(parts) => describe::any_span(&all(parts)),
        Part::Gap(width) => describe::gap(*width),
        Part::Not(parts, pre, post) => describe::without(&two(parts), *pre, *post),
        Part::First(part, end) => describe::first(&shown_part(part), *end),
        Part::Containing(parts) => describe::two("SpanContaining", &two(parts)),
        Part::Within(parts) => describe::two("SpanWithin", &two(parts)),
        Part::As(field, part) => describe::masked(&shown_part(part), field),
    }
}

impl TextQuery {
    /// The explanation of `doc`'s score in the segment `reader`, or `None` where it does not match.
    ///
    /// # Errors
    ///
    /// When the segment's postings cannot be read.
    pub fn explanation(
        &self,
        reader: &SegmentReader,
        doc: DocId,
    ) -> tantivy::Result<Option<Explanation>> {
        let mut scorer = self.score_segment(reader, 1.0)?;
        if tantivy::DocSet::seek(&mut scorer, doc) != doc {
            return Ok(None);
        }
        let score = tantivy::query::Scorer::score(&mut scorer);
        let norms = self.norms(reader);
        let length = norms.as_ref().map_or(0, |norms| norms.first(doc));
        let encoded = int_to_byte4(length);
        let cache = self.stats.norm_cache();
        let mut matching = Vec::new();
        for (clause, mut docs) in self.clauses.iter().zip(self.clause_docs(reader, 1.0)?) {
            if let Some(freq) = docs.freq_at(doc) {
                let value = docs.score_at(encoded, &cache);
                matching.push(self.weight(clause, doc, freq, value, encoded));
            }
        }
        if self.clauses.len() == 1 {
            return Ok(matching.pop());
        }
        let mut sum = Explanation::new("sum of:", score);
        for clause in matching {
            sum.add_detail(clause);
        }
        Ok(Some(sum))
    }

    /// The query as Lucene shows it, without boosts.
    #[must_use]
    pub fn shown(&self) -> String {
        let clauses = self.clauses.iter();
        let clauses: Vec<String> = clauses.map(|clause| shown(&self.path, clause)).collect();
        let all = clauses.join(" ");
        if self.minimum > 1 {
            format!("({all})~{}", self.minimum)
        } else {
            all
        }
    }

    /// The explanation of one clause, which scores `value`.
    fn weight(
        &self,
        clause: &Clause,
        doc: DocId,
        freq: f32,
        value: f32,
        length: u8,
    ) -> Explanation {
        let phrase = clause.terms.len() > 1;
        self.stats.explain(&Scored {
            shown: &shown(&self.path, clause),
            similarity: PER_FIELD,
            doc,
            score: value,
            boost: self.boost * clause.boost,
            idf: clause.idf,
            held: &clause.held,
            is_sum: phrase,
            freq,
            freq_name: match clause.term() {
                Some(_) => "",
                None if phrase => "phraseFreq",
                None => "termFreq",
            },
            length,
        })
    }
}
/// The text of a `_text` term: its JSON path, the end-of-path byte, the type byte, then the word.
fn word(term: &tantivy::Term) -> &str {
    let bytes = term.serialized_value_bytes();
    bytes
        .iter()
        .position(|&byte| byte == 0)
        .and_then(|end| bytes.get(end + 2..))
        .and_then(|word| std::str::from_utf8(word).ok())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests;
