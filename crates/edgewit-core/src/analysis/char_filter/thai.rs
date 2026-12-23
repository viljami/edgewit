//! Lucene 10.6's `ThaiCharFilter`: the marks and vowels that Thai can write in several ways, in one. The dictionary has only
//! that one, so this comes before the search for words. Under the Apache licence 2.0, copyright The Apache Software
//! Foundation.

use crate::analysis::{
    filter::normalization::thai::{
        LAKKHANGYAO, NIKHAHIT, SARA_AA, SARA_AE, SARA_AM, SARA_E, is_silent_or_tone, is_vowel_mark,
        keeps_lakkhangyao,
    },
    offsets::Edit,
};

/// What to replace in `text`.
pub fn edits(text: &str) -> Vec<Edit> {
    let mut edits = Vec::new();
    let mut chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut before = None;
    let mut at = 0;
    while let Some(&(start, c)) = chars.get(at) {
        let char_after = |n: usize| chars.get(at + n).map(|(_, c)| *c);
        let (taken, with) = match (c, char_after(1), char_after(2)) {
            ('\u{200B}'..='\u{200D}' | '\u{FEFF}', ..) => (1, vec![]),
            _ if before == Some(c) && is_mark(c) => (1, vec![]),
            (SARA_E, Some(SARA_E), _) => (2, vec![SARA_AE]),
            (NIKHAHIT, Some(SARA_AA), _) => (2, vec![SARA_AM]),
            (NIKHAHIT, Some(tone), Some(SARA_AA)) if is_silent_or_tone(tone) => {
                (3, vec![tone, SARA_AM])
            }
            (tone, Some(vowel), _) if is_silent_or_tone(tone) && is_vowel_mark(vowel) => {
                chars[at].1 = vowel;
                chars[at + 1].1 = tone;
                continue;
            }
            (LAKKHANGYAO, ..) if !before.is_some_and(keeps_lakkhangyao) => (1, vec![SARA_AA]),
            _ => (1, vec![c]),
        };
        at += taken;
        before = with.last().copied().or(before);
        let end = chars.get(at).map_or(text.len(), |(start, _)| *start);
        if !text[start..end].chars().eq(with.iter().copied()) {
            let with = with.into_iter().collect();
            edits.push(Edit { start, end, with });
        }
    }
    edits
}

/// What stands above or below a letter.
fn is_mark(c: char) -> bool {
    is_vowel_mark(c) || matches!(c, '\u{E48}'..='\u{E4E}')
}
