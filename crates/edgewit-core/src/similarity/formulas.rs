//! What each formula makes of a word in a text, as Lucene 10 computes it in `double`. The names of the parameters are
//! those of the papers that Lucene cites.
//! <https://lucene.apache.org/core/10_4_0/core/org/apache/lucene/search/similarities/package-summary.html>

use super::statistics::Counts;

/// `DFR`: how far a word is from being spread by chance.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Dfr {
    pub model: Model,
    pub effect: Effect,
    pub normalization: Normalization,
}

/// `basic_model`: how much a word tells, by how likely it is there by chance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Model {
    /// `g`
    Geometric,
    /// `if`
    Occurrences,
    /// `in`
    Documents,
    /// `ine`
    ExpectedDocuments,
}

/// `after_effect`: how much less a word tells when it is there again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    /// `b`
    Bernoulli,
    /// `l`
    Laplace,
}

/// `normalization`: how often a word would be there in a text of another length.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Normalization {
    None,
    /// `h1`, with its `c`.
    H1(f32),
    /// `h2`, with its `c`.
    H2(f32),
    /// `h3`, with its `c`, which Lucene calls mu.
    H3(f32),
    Z(f32),
}

/// `IB`: how much a word tells, by how it is spread.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ib {
    pub distribution: Distribution,
    pub lambda: Lambda,
    pub normalization: Normalization,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Distribution {
    /// `ll`
    LogLogistic,
    /// `spl`
    PowerLaw,
}

/// `lambda`: how common a word is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lambda {
    /// `df`
    Documents,
    /// `ttf`
    Occurrences,
}

/// `independence_measure`: how much more often a word is in a text than in all texts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Independence {
    Standardized,
    Saturated,
    ChiSquared,
}

fn log2(x: f64) -> f64 {
    x.ln() / std::f64::consts::LN_2
}

impl Normalization {
    pub(super) fn frequency(self, counts: Counts, freq: f64, length: f64) -> f64 {
        match self {
            Self::None => freq,
            Self::H1(c) => freq * f64::from(c) * (counts.average() / length),
            Self::H2(c) => freq * log2(1.0 + f64::from(c) * counts.average() / length),
            Self::H3(mu) => {
                // Lucene computes this part in `float`.
                let share = (counts.single_occurrences() + 1.0) / (counts.single_words() + 1.0);
                (freq + f64::from(mu * share)) / (length + f64::from(mu)) * f64::from(mu)
            }
            Self::Z(z) => freq * (counts.average() / length).powf(f64::from(z)),
        }
    }
}

impl Model {
    /// The score of a word that is there `frequency` times, of which the after effect leaves `effect`.
    pub(super) fn score(self, counts: Counts, frequency: f64, effect: f64) -> f64 {
        let (documents, held, occurrences) =
            (counts.documents(), counts.held(), counts.occurrences());
        let rarity = match self {
            Self::Geometric => {
                let lambda = counts.lambda();
                let first = log2(lambda + 1.0);
                let each = log2((1.0 + lambda) / lambda);
                return (each - (each - first) / (1.0 + frequency)) * effect;
            }
            Self::Occurrences => log2(1.0 + (documents + 1.0) / (occurrences + 0.5)),
            Self::Documents => log2((documents + 1.0) / (held + 0.5)),
            Self::ExpectedDocuments => log2((documents + 1.0) / (counts.expected() + 0.5)),
        };
        rarity * effect * (1.0 - 1.0 / (1.0 + frequency))
    }
}

impl Effect {
    /// What it leaves, times one more than the frequency.
    pub(super) fn factor(self, counts: Counts) -> f64 {
        match self {
            Self::Bernoulli => (counts.occurrences() + 2.0) / (counts.held() + 1.0),
            Self::Laplace => 1.0,
        }
    }
}

impl Lambda {
    pub(super) fn of(self, counts: Counts) -> f32 {
        let share =
            |held: f64| super::statistics::single((held + 1.0) / (counts.documents() + 1.0));
        // Lucene keeps away from 1, with which `spl` cannot compute.
        let (share, beside) = match self {
            Self::Documents => (share(counts.held()), 1.0_f32.next_down()),
            Self::Occurrences => (share(counts.occurrences()), 1.0_f32.next_up()),
        };
        if share.to_bits() == 1.0_f32.to_bits() {
            beside
        } else {
            share
        }
    }
}

impl Distribution {
    pub(super) fn score(self, frequency: f64, lambda: f64) -> f64 {
        match self {
            Self::LogLogistic => -(lambda / (frequency + lambda)).ln(),
            Self::PowerLaw => {
                let mut share = 1.0 - 1.0 / (frequency + 1.0);
                if share >= 1.0 {
                    share = 1.0_f64.next_down();
                }
                let mut power = lambda.powf(share);
                if power.to_bits() == lambda.to_bits() {
                    power = if lambda < 1.0 {
                        lambda.next_up()
                    } else {
                        lambda.next_down()
                    };
                }
                (-((power - lambda) / (1.0 - lambda)).ln()).max(0.0)
            }
        }
    }
}

impl Independence {
    pub(super) fn measure(self, freq: f64, expected: f64) -> f64 {
        let more = freq - expected;
        match self {
            Self::Standardized => more / expected.sqrt(),
            Self::Saturated => more / expected,
            Self::ChiSquared => more * more / expected,
        }
    }

    /// 0 for a word that is there as often as chance has it, or less.
    pub(super) fn score(self, counts: Counts, freq: f64, length: f64) -> f64 {
        let expected = counts.expected_in(length);
        if freq <= expected {
            return 0.0;
        }
        log2(self.measure(freq, expected) + 1.0)
    }
}

/// `LMDirichlet`, never below 0.
pub(super) fn dirichlet(mu: f32, counts: Counts, (freq, length): (f64, f64), boost: f64) -> f64 {
    let (term, norm) = dirichlet_parts(mu, counts, freq, length);
    let score = boost * (term + norm);
    if score > 0.0 { score } else { 0.0 }
}

/// The weight of the word, and what the length of the text takes from it.
pub(super) fn dirichlet_parts(mu: f32, counts: Counts, freq: f64, length: f64) -> (f64, f64) {
    let mu = f64::from(mu);
    let term = (1.0 + freq / (mu * counts.probability())).ln();
    (term, (mu / (length + mu)).ln())
}

/// `LMJelinekMercer`.
pub(super) fn jelinek_mercer(lambda: f32, counts: Counts, freq: f64, length: f64) -> f64 {
    let here = f64::from(1.0 - lambda) * freq / length;
    (1.0 + here / (f64::from(lambda) * counts.probability())).ln()
}
