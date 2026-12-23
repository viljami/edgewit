//! A [`TextQuery`]'s explanation of one document's score, as Lucene's `BM25Similarity.explain` gives it for
//! `_explain` (ADR 0045): each matching clause's weight, from its boost, idf and tf, summed when several match.

use tantivy::{DocId, SegmentReader, query::Explanation};

use crate::search::describe::java_float;

use super::{
    B, Clause, K1, TextQuery, byte4_to_int, f32_of, int_to_byte4, norm_cache, norms, u32_f32,
    u64_f64,
};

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
        let norms = norms(reader, &self.path);
        let length = norms.as_ref().map_or(0, |norms| norms.first(doc));
        let encoded = int_to_byte4(length);
        let inverse = norm_cache(self.stats.avgdl())[usize::from(encoded)];
        let mut matching = Vec::new();
        for (clause, mut docs) in self.clauses.iter().zip(self.clause_docs(reader, 1.0)?) {
            if let Some(freq) = docs.freq_at(doc) {
                let value = docs.score(inverse);
                matching.push(self.weight(
                    clause,
                    doc,
                    freq,
                    value,
                    u32_f32(byte4_to_int(encoded)),
                ));
            }
        }
        if matching.len() == 1 {
            return Ok(matching.pop());
        }
        let mut sum = Explanation::new("sum of:", score);
        for clause in matching {
            sum.add_detail(clause);
        }
        Ok(Some(sum))
    }

    /// `weight(field:term in doc) [PerFieldSimilarity], result of:` for one clause scoring `value`.
    fn weight(&self, clause: &Clause, doc: DocId, freq: f32, value: f32, dl: f32) -> Explanation {
        let phrase = clause.terms.len() > 1;
        let mut words: Vec<&str> = clause.terms.iter().map(|(term, _)| word(term)).collect();
        let others: Vec<&str> = clause.others.iter().map(word).collect();
        let any = words.pop().map(|last| match others.as_slice() {
            [] => last.to_owned(),
            _ => format!("({last} {})", others.join(" ")),
        });
        words.extend(any.as_deref());
        let shown = if phrase {
            let slop = if clause.slop > 0 {
                format!("~{}", clause.slop)
            } else {
                String::new()
            };
            format!("\"{}\"{slop}", words.join(" "))
        } else {
            words.concat()
        };
        let mut weight = Explanation::new_with_string(
            format!(
                "weight({}:{shown} in {doc}) [PerFieldSimilarity], result of:",
                self.path
            ),
            value,
        );
        let mut score = Explanation::new_with_string(
            format!(
                "score(freq={}), computed as boost * idf * tf from:",
                java_float(freq)
            ),
            value,
        );
        if clause.boost.to_bits() != 1.0_f32.to_bits() {
            score.add_const("boost", clause.boost);
        }
        score.add_detail(self.idf(clause, phrase));
        score.add_detail(self.tf(freq, dl, phrase));
        weight.add_detail(score);
        weight
    }

    fn idf(&self, clause: &Clause, phrase: bool) -> Explanation {
        let mut terms = clause.doc_freqs.iter().map(|&doc_freq| {
            let mut idf = Explanation::new(
                "idf, computed as log(1 + (N - n + 0.5) / (n + 0.5)) from:",
                self.stats.idf(doc_freq),
            );
            idf.add_const("n, number of documents containing term", count(doc_freq));
            idf.add_const(
                "N, total number of documents with field",
                count(self.stats.doc_count),
            );
            idf
        });
        if !phrase && let Some(one) = terms.next() {
            return one;
        }
        let mut sum = Explanation::new("idf, sum of:", clause.idf);
        for idf in terms {
            sum.add_detail(idf);
        }
        sum
    }

    fn tf(&self, freq: f32, dl: f32, phrase: bool) -> Explanation {
        let avgdl = self.stats.avgdl();
        let norm = K1 * ((1.0 - B) + B * dl / avgdl);
        let mut tf = Explanation::new(
            "tf, computed as freq / (freq + k1 * (1 - b + b * dl / avgdl)) from:",
            freq / (freq + norm),
        );
        if phrase {
            tf.add_detail(Explanation::new_with_string(
                format!("phraseFreq={}", java_float(freq)),
                freq,
            ));
        } else {
            tf.add_const("freq, occurrences of term within document", freq);
        }
        tf.add_const("k1, term saturation parameter", K1);
        tf.add_const("b, length normalization parameter", B);
        tf.add_const("dl, length of field", dl);
        tf.add_const("avgdl, average length of field", avgdl);
        tf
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

/// A document count as the explanation's `f32`, which `_explain` shows as a whole number.
fn count(value: u64) -> f32 {
    f32_of(u64_f64(value))
}

#[cfg(test)]
mod tests;
