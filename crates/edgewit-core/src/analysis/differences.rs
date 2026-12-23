//! How far apart the shortest and the longest piece that a component makes may be: two settings of an index.

/// The limits an index was given; one that is `None` has OpenSearch's default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Differences {
    /// `index.max_ngram_diff`.
    pub ngrams: Option<u64>,
    /// `index.max_shingle_diff`.
    pub shingles: Option<u64>,
}

impl Differences {
    /// Those of an index whose components are not checked again.
    pub const ANY: Self = Self {
        ngrams: Some(u64::MAX),
        shingles: Some(u64::MAX),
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
}
