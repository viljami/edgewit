//! How alike two words are, from 0 to 1, as Lucene measures it in UTF-16 units.
//! <https://github.com/apache/lucene/tree/releases/lucene/10.6.0/lucene/suggest/src/java/org/apache/lucene/search/spell>

use num_traits::AsPrimitive;

use crate::error::IndexError;

/// `string_distance`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Distance {
    /// `internal` and `damerau_levenshtein`, which measure alike: an insertion, a deletion, another letter and two
    /// swapped letters are one edit each, of as many as the shorter word has letters. Finding a word gives it.
    Edits,
    Levenshtein,
    JaroWinkler,
    Pairs,
}

impl Distance {
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for another name, which it shows as `shown`.
    pub fn parse(name: &str, shown: &str) -> Result<Self, IndexError> {
        Ok(match name.to_lowercase().as_str() {
            "internal" | "damerau_levenshtein" => Self::Edits,
            "levenshtein" => Self::Levenshtein,
            "jaro_winkler" => Self::JaroWinkler,
            "ngram" => Self::Pairs,
            _ => {
                let reason = format!("Illegal distance option {shown}");
                return Err(IndexError::illegal_argument(reason));
            }
        })
    }

    /// How alike `word` and `other` are; `None` when their edits say so.
    pub fn between(self, word: &str, other: &str) -> Option<f32> {
        let measure = match self {
            Self::Edits => return None,
            Self::Levenshtein => levenshtein,
            Self::JaroWinkler => jaro_winkler,
            Self::Pairs => pairs,
        };
        let units = |text: &str| text.encode_utf16().collect::<Vec<u16>>();
        Some(measure(&units(word), &units(other)))
    }
}

/// Lucene's `LevenshteinDistance`: the edits of as many as the longer word has letters. Swapped letters are two.
fn levenshtein(a: &[u16], b: &[u16]) -> f32 {
    share_kept(a, b, |i, j| if a[i] == b[j] { 0.0 } else { 1.0 })
}

/// Lucene's `NGramDistance` for pairs of letters.
fn pairs(a: &[u16], b: &[u16]) -> f32 {
    if a.len() < 2 || b.len() < 2 {
        let same = a.iter().zip(b).filter(|(a, b)| a == b).count();
        let (same, longest): (f32, f32) = (same.as_(), a.len().max(b.len()).as_());
        return same / longest;
    }
    // The first letter's pair starts with none.
    let pair = |word: &[u16], at: usize| [if at == 0 { 0 } else { word[at - 1] }, word[at]];
    share_kept(a, b, |i, j| {
        let (first, second) = (pair(a, i), pair(b, j));
        let mut wrong = 0.0_f32;
        let mut counted = 2.0_f32;
        for (x, y) in first.into_iter().zip(second) {
            if x != y {
                wrong += 1.0;
            } else if x == 0 {
                counted -= 1.0;
            }
        }
        wrong / counted
    })
}

/// 1 less the cheapest way from `a` to `b` for each letter of the longer one, where a letter more or less costs 1, and
/// `cost` says what the letters at two places cost.
fn share_kept(a: &[u16], b: &[u16], cost: impl Fn(usize, usize) -> f32) -> f32 {
    let mut above: Vec<f32> = (0..=a.len()).map(AsPrimitive::as_).collect();
    for j in 0..b.len() {
        let mut row = vec![(j + 1).as_()];
        for i in 0..a.len() {
            let cheapest = f32::min(row[i] + 1.0, above[i + 1] + 1.0);
            row.push(cheapest.min(above[i] + cost(i, j)));
        }
        above = row;
    }
    let longest: f32 = a.len().max(b.len()).as_();
    1.0 - above[a.len()] / longest
}

/// Lucene's `JaroWinklerDistance`: the letters that two words share at near places, and more for a shared start.
fn jaro_winkler(a: &[u16], b: &[u16]) -> f32 {
    let (long, short) = if a.len() > b.len() { (a, b) } else { (b, a) };
    let range = (long.len() / 2).saturating_sub(1);
    let mut taken = vec![false; long.len()];
    let mut shared = Vec::new();
    for (at, unit) in short.iter().enumerate() {
        let places = at.saturating_sub(range)..(at + range + 1).min(long.len());
        if let Some(place) = places.into_iter().find(|&i| !taken[i] && long[i] == *unit) {
            taken[place] = true;
            shared.push(*unit);
        }
    }
    if shared.is_empty() {
        return 0.0;
    }
    let in_long = long.iter().zip(&taken).filter(|(_, taken)| **taken);
    let moved = shared.iter().zip(in_long).filter(|(x, (y, _))| x != y);
    let moved: f32 = (moved.count() / 2).as_();
    let start: f32 = a.iter().zip(b).take_while(|(x, y)| x == y).count().as_();
    let matches: f32 = shared.len().as_();
    let (a, b, longest): (f32, f32, f32) = (a.len().as_(), b.len().as_(), long.len().as_());
    let jaro = (matches / a + matches / b + (matches - moved) / matches) / 3.0;
    if jaro < 0.7 {
        return jaro;
    }
    jaro + f32::min(0.1, 1.0 / longest) * start * (1.0 - jaro)
}

#[cfg(test)]
mod tests;
