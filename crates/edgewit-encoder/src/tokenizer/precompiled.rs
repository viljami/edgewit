//! The table of characters that a `SentencePiece` model has for its normalization: a trie in a double array, and the texts
//! that it points to.

use base64::{Engine, prelude::BASE64_STANDARD};
use unicode_segmentation::UnicodeSegmentation;

/// The most bytes of characters that belong together which are looked up as one.
const TOGETHER: usize = 6;

/// The table.
#[derive(Debug)]
pub struct Precompiled {
    units: Vec<u32>,
    /// The texts, each with a zero after it.
    texts: String,
}

const fn has_leaf(unit: u32) -> bool {
    (unit >> 8) & 1 == 1
}

const fn label(unit: u32) -> u32 {
    unit & 0x8000_00ff
}

const fn offset(unit: u32) -> usize {
    ((unit >> 10) << ((unit & (1 << 9)) >> 6)) as usize
}

impl Precompiled {
    /// Reads the table, in Base64. Nothing when it is damaged.
    #[must_use]
    pub fn read(charsmap: &str) -> Option<Self> {
        let bytes = BASE64_STANDARD.decode(charsmap).ok()?;
        let (size, rest) = bytes.split_first_chunk::<4>()?;
        let (trie, texts) = rest.split_at_checked(u32::from_le_bytes(*size) as usize)?;
        let (units, _) = trie.as_chunks::<4>();
        Some(Self {
            units: units.iter().map(|unit| u32::from_le_bytes(*unit)).collect(),
            texts: String::from_utf8(texts.to_vec()).ok()?,
        })
    }

    /// What `text` becomes, by the shortest beginning of it that the table has.
    fn find(&self, text: &str) -> Option<&str> {
        let mut at = offset(*self.units.first()?);
        for byte in text.bytes().take_while(|byte| *byte != 0) {
            at ^= usize::from(byte);
            let unit = *self.units.get(at)?;
            if label(unit) != u32::from(byte) {
                return None;
            }
            at ^= offset(unit);
            if has_leaf(unit) {
                let start = self.units.get(at)? & !(1 << 31);
                let found = self.texts.get(start as usize..)?;
                return found.split('\0').next();
            }
        }
        None
    }

    /// `text` with each character as the model knows it.
    #[must_use]
    pub fn normalize(&self, text: &str) -> String {
        let mut normal = String::with_capacity(text.len());
        for together in text.graphemes(true) {
            let found = (together.len() < TOGETHER)
                .then(|| self.find(together))
                .flatten();
            if let Some(found) = found {
                normal.push_str(found);
                continue;
            }
            for (at, char) in together.char_indices() {
                let own = &together[at..at + char.len_utf8()];
                normal.push_str(self.find(own).unwrap_or(own));
            }
        }
        normal
    }
}

#[cfg(test)]
mod tests;
