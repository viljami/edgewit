//! Martin Porter's 1980 stemmer for English, as Lucene's `PorterStemFilter` runs it: with the author's later
//! departures (`bli` and `logi` in step 2) and words of one or two letters left alone.
//! <https://tartarus.org/martin/PorterStemmer/>

/// The stem of `word`, which is expected in lower case. Any character but `a`, `e`, `i`, `o`, `u` and some `y`s counts
/// as a consonant.
#[must_use]
pub fn stem(word: &str) -> String {
    let mut word: Vec<char> = word.chars().collect();
    if word.len() > 2 {
        plurals_and_participles(&mut word);
        y_to_i(&mut word);
        replace_longest(&mut word, STEP_2);
        replace_longest(&mut word, STEP_3);
        drop_suffix(&mut word);
        final_e_and_double_l(&mut word);
    }
    word.into_iter().collect()
}

const STEP_2: &[(&str, &str)] = &[
    ("ational", "ate"),
    ("tional", "tion"),
    ("enci", "ence"),
    ("anci", "ance"),
    ("izer", "ize"),
    ("bli", "ble"),
    ("alli", "al"),
    ("entli", "ent"),
    ("eli", "e"),
    ("ousli", "ous"),
    ("ization", "ize"),
    ("ation", "ate"),
    ("ator", "ate"),
    ("alism", "al"),
    ("iveness", "ive"),
    ("fulness", "ful"),
    ("ousness", "ous"),
    ("aliti", "al"),
    ("iviti", "ive"),
    ("biliti", "ble"),
    ("logi", "log"),
];

const STEP_3: &[(&str, &str)] = &[
    ("icate", "ic"),
    ("ative", ""),
    ("alize", "al"),
    ("iciti", "ic"),
    ("ical", "ic"),
    ("ful", ""),
    ("ness", ""),
];

const STEP_4: &[(&str, &str)] = &[
    ("al", ""),
    ("ance", ""),
    ("ence", ""),
    ("er", ""),
    ("ic", ""),
    ("able", ""),
    ("ible", ""),
    ("ant", ""),
    ("ement", ""),
    ("ment", ""),
    ("ent", ""),
    ("sion", "s"),
    ("tion", "t"),
    ("ou", ""),
    ("ism", ""),
    ("ate", ""),
    ("iti", ""),
    ("ous", ""),
    ("ive", ""),
    ("ize", ""),
];

fn is_consonant(word: &[char], at: usize) -> bool {
    match word[at] {
        'a' | 'e' | 'i' | 'o' | 'u' => false,
        'y' => at == 0 || !is_consonant(word, at - 1),
        _ => true,
    }
}

/// How many times a vowel is followed by a consonant in `stem`: Porter's measure `m`.
fn measure(stem: &[char]) -> usize {
    (1..stem.len())
        .filter(|&at| is_consonant(stem, at) && !is_consonant(stem, at - 1))
        .count()
}

fn has_vowel(stem: &[char]) -> bool {
    (0..stem.len()).any(|at| !is_consonant(stem, at))
}

fn ends_in_double_consonant(word: &[char]) -> bool {
    matches!(word, [.., a, b] if a == b) && is_consonant(word, word.len() - 1)
}

/// Whether `word` ends in consonant, vowel, consonant, the last not `w`, `x` or `y`, as `hop` does: the `e` of `hope`
/// is then part of the word.
fn ends_in_short_syllable(word: &[char]) -> bool {
    let n = word.len();
    n > 2
        && is_consonant(word, n - 1)
        && !is_consonant(word, n - 2)
        && is_consonant(word, n - 3)
        && !matches!(word[n - 1], 'w' | 'x' | 'y')
}

/// The length of `word` without `suffix`, if it ends in it.
fn without(word: &[char], suffix: &str) -> Option<usize> {
    let stem = word.len().checked_sub(suffix.len())?;
    word[stem..]
        .iter()
        .copied()
        .eq(suffix.chars())
        .then_some(stem)
}

/// Replaces the longest suffix of `word` that `rules` name, if a vowel and a consonant come before it.
fn replace_longest(word: &mut Vec<char>, rules: &[(&str, &str)]) {
    let longest = rules
        .iter()
        .filter_map(|&(suffix, by)| without(word, suffix).map(|stem| (stem, by)))
        .min_by_key(|&(stem, _)| stem);
    if let Some((stem, by)) = longest
        && measure(&word[..stem]) > 0
    {
        word.truncate(stem);
        word.extend(by.chars());
    }
}
fn plurals_and_participles(word: &mut Vec<char>) {
    if word.ends_with(&['s']) {
        if without(word, "sses").is_some() || without(word, "ies").is_some() {
            word.truncate(word.len() - 2);
        } else if !word.ends_with(&['s', 's']) {
            word.pop();
        }
    }
    if let Some(stem) = without(word, "eed") {
        if measure(&word[..stem]) > 0 {
            word.pop();
        }
        return;
    }
    let Some(stem) = without(word, "ed").or_else(|| without(word, "ing")) else {
        return;
    };
    if !has_vowel(&word[..stem]) {
        return;
    }
    word.truncate(stem);
    let lost_an_e = ["at", "bl", "iz"]
        .iter()
        .any(|end| without(word, end).is_some());
    if lost_an_e {
        word.push('e');
    } else if ends_in_double_consonant(word) {
        if !matches!(word.last(), Some('l' | 's' | 'z')) {
            word.pop();
        }
    } else if measure(word) == 1 && ends_in_short_syllable(word) {
        word.push('e');
    }
}

fn y_to_i(word: &mut [char]) {
    if let [stem @ .., last @ 'y'] = word
        && has_vowel(stem)
    {
        *last = 'i';
    }
}

fn drop_suffix(word: &mut Vec<char>) {
    // `sion` and `tion` keep their first letter, which counts in the measure.
    let longest = STEP_4
        .iter()
        .filter_map(|&(suffix, kept)| without(word, suffix).map(|stem| (stem, kept.len())))
        .min_by_key(|&(stem, _)| stem);
    if let Some((stem, kept)) = longest
        && measure(&word[..stem + kept]) > 1
    {
        word.truncate(stem + kept);
    }
}

fn final_e_and_double_l(word: &mut Vec<char>) {
    if let [stem @ .., 'e'] = word.as_slice() {
        let m = measure(stem);
        if m > 1 || (m == 1 && !ends_in_short_syllable(stem)) {
            word.pop();
        }
    }
    if word.ends_with(&['l', 'l']) && measure(word) > 1 {
        word.pop();
    }
}

#[cfg(test)]
mod tests;
