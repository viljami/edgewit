//! Stemmers made of rules about the end of a word.

/// A word must have more letters than the number; then the first text at its end becomes the second.
pub type Rule = (usize, &'static str, &'static str);

/// Follows the first of `rules` that fits `word`; whether one did.
pub fn apply(word: &mut Vec<char>, rules: &[Rule]) -> bool {
    for &(longer, ending, replacement) in rules {
        if let Some(stem) = without(word, longer, ending) {
            word.truncate(stem);
            word.extend(replacement.chars());
            return true;
        }
    }
    false
}

/// How many letters are before `ending` in a `word` of more than `longer` letters.
pub fn without(word: &[char], longer: usize, ending: &str) -> Option<usize> {
    let stem = word.len().checked_sub(ending.chars().count())?;
    (word.len() > longer && word[stem..].iter().copied().eq(ending.chars())).then_some(stem)
}
