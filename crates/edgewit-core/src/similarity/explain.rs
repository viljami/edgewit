//! How a formula came to a score, as Lucene explains it.

use tantivy::query::Explanation;

use super::{
    Formula, Terms,
    formulas::{
        Dfr, Distribution, Effect, Ib, Independence, Lambda, Model, Normalization, dirichlet_parts,
    },
    statistics::{Counts, single},
};
use crate::{search::describe::java_float, stop};

/// Between a whole number and what it is, in the description of an explanation that shows it as one.
const COUNT: char = '\u{1}';

const FREQUENCY: &str = "tfn, normalized term frequency";
const DOCUMENTS: &str = "N, total number of documents with field";
const HELD: &str = "n, number of documents containing term";

/// The explanation of a whole number: a document count, say. It is shown without a fraction.
#[must_use]
pub fn whole(what: &str, count: u64) -> Explanation {
    let value = single(num_traits::AsPrimitive::<f64>::as_(count));
    Explanation::new_with_string(format!("{count}{COUNT}{what}"), value)
}

/// The number of an explanation from [`whole`] and what it is.
#[must_use]
pub fn counted(description: &str) -> Option<(u64, &str)> {
    let (count, what) = description.split_once(COUNT)?;
    Some((count.parse().ok()?, what))
}

/// A number and what it is computed from.
pub(super) fn of(
    what: impl Into<String>,
    value: f32,
    details: impl IntoIterator<Item = Explanation>,
) -> Explanation {
    let mut explanation = Explanation::new_with_string(what.into(), value);
    for detail in details {
        explanation.add_detail(detail);
    }
    explanation
}

fn number(what: &'static str, value: f32) -> Explanation {
    Explanation::new(what, value)
}

fn double(what: &'static str, value: f64) -> Explanation {
    number(what, single(value))
}

/// A word in a text.
struct Seen<'a> {
    counts: Counts,
    /// How often it is there, as the explanation shows it.
    freq: &'a Explanation,
    times: f64,
    length: f64,
    boost: f32,
}

impl Terms {
    /// How `freq`, the explanation of how often the clause is in a text whose length is kept as `length`, comes to a
    /// score.
    #[must_use]
    pub fn explain(&self, freq: &Explanation, length: u8) -> Explanation {
        let (formula, counts, boost) = self.parts();
        if let Formula::Scripted(script) = formula {
            let seen = self.seen(freq.value(), length);
            return script.explain_together(&seen).unwrap_or_else(|error| {
                stop::fail(error);
                Explanation::new("", 0.0)
            });
        }
        let mut each = counts.iter().map(|&counts| {
            let seen = Seen {
                counts,
                freq,
                times: freq.value().into(),
                length: counts.length(length),
                boost,
            };
            seen.explain(formula, self.of_word(counts, freq.value(), length))
        });
        if counts.len() == 1
            && let Some(one) = each.next()
        {
            return one;
        }
        of("sum of:", self.score(freq.value(), length), each)
    }
}

impl Seen<'_> {
    fn explain(&self, formula: &Formula, score: f32) -> Explanation {
        let (name, computed, details) = match formula {
            Formula::Dfr(dfr) => (
                "DFRSimilarity",
                "boost * basicModel.score(stats, tfn) * afterEffect.score(stats, tfn)",
                self.dfr(*dfr),
            ),
            Formula::Ib(ib) => (
                "IBSimilarity",
                "boost * distribution.score(stats, normalization.tfn(stats, freq, docLen), lambda.lambda(stats))",
                self.ib(*ib),
            ),
            Formula::Dfi(measure) => {
                let Some(details) = self.dfi(*measure) else {
                    let shown = java_float(self.freq.value());
                    return of(
                        format!("score(DFISimilarity, freq={shown}), equals to 0"),
                        0.0,
                        [],
                    );
                };
                ("DFISimilarity", "boost * log2(measure + 1)", details)
            }
            Formula::Dirichlet { mu } => (
                "LMDirichletSimilarity",
                "boost * (term weight + document norm)",
                self.dirichlet(*mu),
            ),
            Formula::JelinekMercer { lambda } => (
                "LMJelinekMercerSimilarity",
                "boost * log(1 + ((1 - lambda) * freq / dl) /(lambda * P))",
                self.jelinek_mercer(*lambda),
            ),
            // They have explanations of their own.
            Formula::Bm25 { .. }
            | Formula::LegacyBm25 { .. }
            | Formula::Boost
            | Formula::Scripted(_) => ("", "", Vec::new()),
        };
        let freq = java_float(self.freq.value());
        let what = format!("score({name}, freq={freq}), computed as {computed} from:");
        of(what, score, details)
    }

    /// The boost, unless it is 1.
    fn boost(&self, what: &'static str) -> Vec<Explanation> {
        let counts = self.boost.to_bits() != 1.0_f32.to_bits();
        counts
            .then(|| number(what, self.boost))
            .into_iter()
            .collect()
    }

    fn dfr(&self, dfr: Dfr) -> Vec<Explanation> {
        let frequency = dfr
            .normalization
            .frequency(self.counts, self.times, self.length);
        let effect = dfr.effect.factor(self.counts);
        let score = dfr.model.score(self.counts, frequency, effect);
        let mut details = self.boost("boost, query boost");
        details.push(self.normalized(dfr.normalization, frequency));
        details.push(self.model(dfr.model, frequency, score * (1.0 + frequency) / effect));
        details.push(self.effect(dfr.effect, frequency, effect / (1.0 + frequency)));
        details
    }

    fn normalized(&self, normalization: Normalization, frequency: f64) -> Explanation {
        let times = double(
            "tf, number of occurrences of term in the document",
            self.times,
        );
        let average = double(
            "avgfl, average length of field across all documents",
            self.counts.average(),
        );
        let length = double("fl, field length of the document", self.length);
        let (what, details) = match normalization {
            Normalization::None => return whole("no normalization", 1),
            Normalization::H1(c) => (
                "NormalizationH1, computed as tf * c * (avgfl / fl) from:",
                vec![times, number("c, hyper-parameter", c), average, length],
            ),
            Normalization::H2(c) => (
                "NormalizationH2, computed as tf * log2(1 + c * avgfl / fl) from:",
                vec![times, number("c, hyper-parameter", c), average, length],
            ),
            Normalization::H3(mu) => (
                "NormalizationH3, computed as (tf + mu * ((F+1) / (T+1))) / (fl + mu) * mu from:",
                vec![
                    times,
                    number("mu, smoothing parameter", mu),
                    number(
                        "F,  total number of occurrences of term across all documents",
                        self.counts.single_occurrences(),
                    ),
                    number(
                        "T, total number of tokens of the field across all documents",
                        self.counts.single_words(),
                    ),
                    length,
                ],
            ),
            Normalization::Z(z) => (
                "NormalizationZ, computed as tf * Math.pow(avgfl / fl, z) from:",
                vec![
                    times,
                    average,
                    length,
                    number("z, relates to specificity of the language", z),
                ],
            ),
        };
        of(what, single(frequency), details)
    }

    fn model(&self, model: Model, frequency: f64, score: f64) -> Explanation {
        let counts = self.counts;
        let frequency = double(FREQUENCY, frequency);
        let documents = || whole(DOCUMENTS, counts.all.documents);
        let (what, details) = match model {
            Model::Geometric => (
                "BasicModelG, computed as log2(lambda + 1) + tfn * log2((1 + lambda) / lambda) from:",
                vec![
                    frequency,
                    of(
                        "lambda, computed as F / (N + F) from:",
                        single(counts.lambda()),
                        [
                            double(
                                "F, total number of occurrences of term across all docs + 1",
                                counts.occurrences() + 1.0,
                            ),
                            double(DOCUMENTS, counts.documents()),
                        ],
                    ),
                ],
            ),
            Model::Occurrences => (
                "BasicModelIF, computed as tfn * log2(1 + (N + 1) / (F + 0.5)) from:",
                vec![
                    frequency,
                    documents(),
                    whole(
                        "F, total number of occurrences of term across all documents",
                        counts.word.occurrences,
                    ),
                ],
            ),
            Model::Documents => (
                "BasicModelIn, computed as tfn * log2((N + 1) / (n + 0.5)) from:",
                vec![frequency, documents(), whole(HELD, counts.word.documents)],
            ),
            Model::ExpectedDocuments => (
                "BasicModelIne, computed as tfn * log2((N + 1) / (ne + 0.5)) from:",
                vec![
                    frequency,
                    of(
                        "ne, computed as N * (1 - Math.pow((N - 1) / N, F)) from:",
                        single(counts.expected()),
                        [
                            double(
                                "F, total number of occurrences of term across all docs",
                                counts.occurrences(),
                            ),
                            double(DOCUMENTS, counts.documents()),
                        ],
                    ),
                ],
            ),
        };
        of(what, single(score), details)
    }

    fn effect(&self, effect: Effect, frequency: f64, value: f64) -> Explanation {
        let frequency = || double(FREQUENCY, frequency);
        match effect {
            Effect::Bernoulli => of(
                "AfterEffectB, computed as (F + 1) / (n * (tfn + 1)) from:",
                single(value),
                [
                    frequency(),
                    whole(
                        "F, total number of occurrences of term across all documents + 1",
                        self.counts.word.occurrences,
                    ),
                    whole(
                        "n, number of documents containing term + 1",
                        self.counts.word.documents,
                    ),
                    frequency(),
                ],
            ),
            Effect::Laplace => of(
                "AfterEffectL, computed as 1 / (tfn + 1) from:",
                single(value),
                [frequency()],
            ),
        }
    }

    fn ib(&self, ib: Ib) -> Vec<Explanation> {
        let counts = self.counts;
        let frequency = ib.normalization.frequency(counts, self.times, self.length);
        let normalized = self.normalized(ib.normalization, frequency);
        let lambda = ib.lambda.of(counts);
        let documents = whole(DOCUMENTS, counts.all.documents);
        let shown = match ib.lambda {
            Lambda::Documents => of(
                "LambdaDF, computed as (n + 1) / (N + 1) from:",
                lambda,
                [whole(HELD, counts.word.documents), documents],
            ),
            Lambda::Occurrences => of(
                "LambdaTTF, computed as (F + 1) / (N + 1) from:",
                lambda,
                [
                    whole(
                        "F, total number of occurrences of term across all documents",
                        counts.word.occurrences,
                    ),
                    documents,
                ],
            ),
        };
        // Lucene computes this one with the numbers that it shows.
        let score = ib
            .distribution
            .score(normalized.value().into(), lambda.into());
        let name = match ib.distribution {
            Distribution::LogLogistic => "DistributionLL",
            Distribution::PowerLaw => "DistributionSPL",
        };
        let mut details = self.boost("boost, query boost");
        details.extend([normalized, shown, double(name, score)]);
        details
    }

    /// `None` for a score of 0.
    fn dfi(&self, measure: Independence) -> Option<Vec<Explanation>> {
        let counts = self.counts;
        let expected = counts.expected_in(self.length);
        if self.times <= expected {
            return None;
        }
        let shown = of(
            "expected, computed as (F + 1) * dl / (T + 1) from:",
            single(expected),
            [
                whole(
                    "F, total number of occurrences of term across all docs",
                    counts.word.occurrences,
                ),
                double("dl, length of field", self.length),
                whole("T, total number of tokens in the field", counts.all.words),
            ],
        );
        Some(vec![
            number("boost, query boost", self.boost),
            of(
                "measure, computed as independence.score(freq, expected) from:",
                single(measure.measure(self.times, expected)),
                [self.freq.clone(), shown],
            ),
        ])
    }

    fn dirichlet(&self, mu: f32) -> Vec<Explanation> {
        let (term, norm) = dirichlet_parts(mu, self.counts, self.times, self.length);
        let mut details = self.boost("query boost");
        details.extend([
            number("mu", mu),
            of(
                "term weight, computed as log(1 + freq /(mu * P)) from:",
                single(term),
                [self.here(), self.probability()],
            ),
            double("document norm, computed as log(mu / (dl + mu))", norm),
            double("dl, length of field", self.length),
            double("collection probability", self.counts.probability()),
        ]);
        details
    }

    fn jelinek_mercer(&self, lambda: f32) -> Vec<Explanation> {
        let mut details = self.boost("boost");
        details.extend([
            number("lambda", lambda),
            self.probability(),
            self.here(),
            double("dl, length of field", self.length),
            double("collection probability", self.counts.probability()),
        ]);
        details
    }

    fn here(&self) -> Explanation {
        double(
            "freq, number of occurrences of term in the document",
            self.times,
        )
    }

    fn probability(&self) -> Explanation {
        double(
            "P, probability that the current term is generated by the collection",
            self.counts.probability(),
        )
    }
}
