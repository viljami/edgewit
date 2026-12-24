//! What a shard indexes of the words of `text` fields whose parameters ask for other than each word at each place (ADR
//! 0209): `index_options: docs`, `index_phrases` and `index_prefixes`.

use super::Indexed;
use crate::{
    analysis::kept::Kept,
    mapping::{
        Mappings,
        words::{PAIRS, STARTS},
    },
};

/// Has the texts in `values` indexed as their fields ask for, and adds their pairs and starts under paths of their own.
pub fn keep(mappings: &Mappings, values: &mut Vec<(String, Indexed)>) {
    if mappings.options.is_empty() {
        return;
    }
    let mut added = Vec::new();
    for (path, value) in &mut *values {
        let Indexed::Text(text, analyzer) = value else {
            continue;
        };
        if mappings.keeps_pairs(path) {
            let pairs = analyzer.keeping(Kept::Pairs, false);
            added.push((format!("{path}{PAIRS}"), Indexed::Text(text.clone(), pairs)));
        }
        if let Some(lengths) = mappings.keeps_starts(path) {
            let kept = Kept::Starts {
                min: lengths.min,
                max: lengths.max,
            };
            // Without places nothing reads how often one occurs.
            let starts = analyzer.keeping(kept, !mappings.has_positions(path));
            added.push((
                format!("{path}{STARTS}"),
                Indexed::Text(text.clone(), starts),
            ));
        }
        if mappings.keeps_words_once(path) {
            *analyzer = analyzer.keeping(Kept::Words, true);
        }
    }
    values.append(&mut added);
}

#[cfg(test)]
mod tests;
