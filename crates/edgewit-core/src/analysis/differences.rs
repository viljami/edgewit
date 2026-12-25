//! How far apart the shortest and the longest piece that a component makes may be, two settings of an index, and how much
//! synonym rules may say.

/// The limits an index was given; one that is `None` has OpenSearch's default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Differences {
    /// `index.max_ngram_diff`.
    pub ngrams: Option<u64>,
    /// `index.max_shingle_diff`.
    pub shingles: Option<u64>,
    /// No setting: only [`Self::ANY`] has another than the default.
    pub synonyms: Option<usize>,
    /// No setting either: whether the definitions are of an index that exists, which a node keeps also without the files
    /// that its analyzers read.
    pub stored: bool,
}

impl Differences {
    /// Those of an index whose components are not checked again.
    pub const ANY: Self = Self {
        ngrams: Some(u64::MAX),
        shingles: Some(u64::MAX),
        synonyms: Some(usize::MAX),
        stored: true,
    };

    /// Those of such an index that reads synonyms sets, whose rules may be new.
    pub const NEW_SYNONYMS: Self = Self {
        synonyms: None,
        ..Self::ANY
    };

    #[must_use]
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// What `max_gram` and `min_gram` may differ by.
    #[must_use]
    pub fn ngrams(&self) -> u64 {
        self.ngrams.unwrap_or(1)
    }

    /// What `max_shingle_size` and `min_shingle_size` may differ by.
    #[must_use]
    pub fn shingles(&self) -> u64 {
        self.shingles.unwrap_or(3)
    }

    /// How many times the rules of one filter may let a phrase stand for another. A rule of `n` equal words does so
    /// `n * (n - 1)` times: a long one would take all memory, and writes wait while the rules of a set are read.
    #[must_use]
    pub fn synonyms(&self) -> usize {
        self.synonyms.unwrap_or(1_000_000)
    }
}
