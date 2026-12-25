//! The parts of a word between two places where it can be hyphenated, after Lucene 10.6's
//! `HyphenationCompoundWordTokenFilter`. Under the Apache licence 2.0, copyright The Apache Software Foundation.

use std::sync::Arc;

use super::{Compound, patterns::Patterns};
use crate::{
    analysis::{files, params::Params, refusal::Refusal},
    error::IndexError,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hyphenated {
    patterns: Arc<Patterns>,
    /// `min_subword_size` and `max_subword_size`.
    shortest: usize,
    longest: usize,
    /// `no_sub_matches`: no part inside another.
    no_inner: bool,
    /// `no_overlapping_matches`: no part that starts inside another.
    no_overlap: bool,
}

impl Hyphenated {
    /// The settings in `params` that only `hyphenation_decompounder` has, for parts of these sizes.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` without a file of patterns, or with one that cannot be read.
    pub fn define(params: &Params, shortest: i32, longest: i32) -> Result<Self, Refusal> {
        let no_inner = params.flag("no_sub_matches", false)?;
        let no_overlap = params.flag("no_overlapping_matches", false)?;
        let name = "hyphenation_patterns_path";
        let path = params.string(name).ok_or_else(|| {
            IndexError::illegal_argument("hyphenation_patterns_path is a required setting.")
        })?;
        let patterns = if params.without_files {
            Patterns::default()
        } else {
            let unread = |reason| {
                IndexError::illegal_argument("Exception while reading hyphenation_patterns_path.")
                    .with_caused_by(reason)
            };
            let path = files::path(&path)?;
            let bytes = std::fs::read(&path);
            let bytes = bytes.map_err(|error| unread(files::reason(&path, &error)))?;
            Patterns::read(&bytes).map_err(|error| unread(files::reason(&path, &error)))?
        };
        Ok(Self {
            patterns: Arc::new(patterns),
            shortest: usize::try_from(shortest).unwrap_or_default(),
            longest: usize::try_from(longest).unwrap_or_default(),
            no_inner,
            no_overlap,
        })
    }

    /// Gives `add` each part of `word` that is in the list of `compound`, until it takes no more.
    pub fn parts(
        &self,
        compound: &Compound,
        word: &str,
        mut add: impl FnMut(String) -> bool,
    ) -> Option<()> {
        let word: Vec<u16> = word.encode_utf16().collect();
        let but_one = word.len().checked_sub(1)?;
        let in_list = |start: usize, length: usize| {
            let part = String::from_utf16(word.get(start..start + length)?).ok()?;
            compound.list.contains(&part).then_some(part)
        };
        let one_each = compound.longest || self.no_inner || self.no_overlap;
        // Also with one letter more, such as an `s` that joins it to nothing.
        if one_each && (in_list(0, word.len()).is_some() || in_list(0, but_one).is_some()) {
            return Some(());
        }
        let places = self.patterns.places(&word)?;
        let last = places.len() - 1;
        // No word of the list is found in a longer part.
        let longest = compound.lengths.last().map_or(0, |length| length + 1);
        let longest = longest.min(self.longest).min(but_one);
        let mut used = 0;
        let mut from = 0;
        while from <= last {
            if self.no_overlap {
                from = from.max(used);
            }
            let start = places[from];
            let until = if self.no_inner { from.max(used) } else { from };
            // All but the last, which can be before others, are in order.
            let near = places[..last].partition_point(|place| *place <= start + longest);
            let ends = (until + 1..near).rev();
            for end in (until < last).then_some(last).into_iter().chain(ends) {
                let Some(length) = places[end].checked_sub(start) else {
                    break;
                };
                if length > longest {
                    continue;
                }
                if length < self.shortest {
                    break;
                }
                let shorter = || in_list(start, length.checked_sub(1)?);
                if let Some(part) = in_list(start, length).or_else(shorter) {
                    add(part).then_some(())?;
                    used = end;
                    if one_each {
                        break;
                    }
                }
            }
            from += 1;
        }
        Some(())
    }
}
