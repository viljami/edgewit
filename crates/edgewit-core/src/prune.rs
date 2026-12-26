//! Which words of a text say enough to keep: what processors for sparse vectors are told by `prune_type` and `prune_ratio`.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/sparse-encoding/>

use crate::error::IndexError;

/// Words, and how much each says.
pub type Words = Vec<(String, f32)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// All words are kept.
    None,
    /// As many as the ratio says.
    TopK,
    /// The strongest, as long as their sum is at most this share of all.
    AlphaMass,
    /// Those with at least this share of the strongest.
    MaxRatio,
    /// Those with at least this weight.
    AbsValue,
}

impl Kind {
    const ALL: [Self; 5] = [
        Self::None,
        Self::TopK,
        Self::AlphaMass,
        Self::MaxRatio,
        Self::AbsValue,
    ];

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::TopK => "top_k",
            Self::AlphaMass => "alpha_mass",
            Self::MaxRatio => "max_ratio",
            Self::AbsValue => "abs_value",
        }
    }

    /// The kind called `name`; none when it is empty.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for another name.
    pub fn named(name: &str) -> Result<Self, IndexError> {
        if name.is_empty() {
            return Ok(Self::None);
        }
        let known = Self::ALL.into_iter().find(|kind| kind.name() == name);
        known.ok_or_else(|| IndexError::illegal_argument(format!("Unknown prune type: {name}")))
    }
}

/// What is kept.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Prune {
    kind: Kind,
    ratio: f32,
}

impl Prune {
    /// Keeps all words.
    pub const NONE: Self = Self {
        kind: Kind::None,
        ratio: 0.0,
    };

    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for a ratio that says nothing to this kind.
    pub fn new(kind: Kind, ratio: f32) -> Result<Self, IndexError> {
        let (is_right, must) = match kind {
            Kind::None => (true, ""),
            Kind::TopK => (
                ratio > 0.0 && ratio.fract() == 0.0,
                "prune_ratio should be positive integer.",
            ),
            Kind::AlphaMass | Kind::MaxRatio => (
                (0.0..1.0).contains(&ratio),
                "prune_ratio should be in the range [0, 1).",
            ),
            Kind::AbsValue => (ratio >= 0.0, "prune_ratio should be non-negative."),
        };
        if is_right {
            return Ok(Self { kind, ratio });
        }
        Err(IndexError::illegal_argument(format!(
            "Illegal prune_ratio {ratio:.6} for prune_type: {}. {must}",
            kind.name()
        )))
    }

    #[must_use]
    pub const fn kind(&self) -> Kind {
        self.kind
    }

    #[must_use]
    pub const fn ratio(&self) -> f32 {
        self.ratio
    }

    /// The words that are kept, and the others.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for a word with a weight that is not above 0.
    pub fn split(&self, words: Words) -> Result<(Words, Words), IndexError> {
        if words.iter().any(|(_, weight)| *weight <= 0.0) {
            return Err(IndexError::illegal_argument(
                "Pruned values must be positive",
            ));
        }
        let least = match self.kind {
            Kind::None => return Ok((words, Words::new())),
            Kind::AbsValue => self.ratio,
            Kind::MaxRatio => {
                let most = words.iter().map(|(_, weight)| *weight).fold(0.0, f32::max);
                self.ratio * most
            }
            Kind::TopK | Kind::AlphaMass => return Ok(self.strongest(words)),
        };
        Ok(words.into_iter().partition(|(_, weight)| *weight >= least))
    }

    /// The words from the strongest down, as many as are kept, and the others.
    fn strongest(self, mut words: Words) -> (Words, Words) {
        words.sort_by(|(_, one), (_, other)| other.total_cmp(one));
        let all: f64 = words.iter().map(|(_, weight)| f64::from(*weight)).sum();
        let most = self.ratio * crate::search::bm25::f32_of(all);
        let (mut count, mut sum) = (0.0, 0.0);
        words.into_iter().partition(|(_, weight)| {
            count += 1.0;
            sum += weight;
            match self.kind {
                Kind::TopK => count <= self.ratio,
                _ => sum <= most,
            }
        })
    }
}

#[cfg(test)]
mod tests;
