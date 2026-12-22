//! Jacques Savoy's light stemmers for French, German, Italian, Portuguese and Spanish, as Lucene has them: under the
//! BSD licence in `LICENSE` beside this file. <http://members.unine.ch/jacques.savoy/clef/>
//!
//! Each is a list of endings. An ending is replaced only in a word of more letters than its rule gives.

/// A word must have more letters than the number; then the first text at its end becomes the second.
type Rule = (usize, &'static str, &'static str);

const GERMAN: [&[Rule]; 2] = [
    &[
        (5, "ern", ""),
        (4, "em", ""),
        (4, "en", ""),
        (4, "er", ""),
        (4, "es", ""),
        (3, "e", ""),
    ],
    &[(5, "est", ""), (4, "er", ""), (4, "en", "")],
];

pub fn german(word: &str) -> String {
    let mut word: Vec<char> = word
        .chars()
        .map(|c| match c {
            'ä' | 'à' | 'á' | 'â' => 'a',
            'ö' | 'ò' | 'ó' | 'ô' => 'o',
            'ï' | 'ì' | 'í' | 'î' => 'i',
            'ü' | 'ù' | 'ú' | 'û' => 'u',
            _ => c,
        })
        .collect();
    let [first, second] = GERMAN;
    if !apply(&mut word, first) {
        after_consonant(&mut word, 3, "s");
    }
    if !apply(&mut word, second) {
        after_consonant(&mut word, 4, "st");
    }
    word.into_iter().collect()
}

/// Takes `ending` off a German word of more than `longer` letters, after some consonants only.
fn after_consonant(word: &mut Vec<char>, longer: usize, ending: &str) {
    if let Some(stem) = without(word, longer, ending)
        && matches!(
            word[stem - 1],
            'b' | 'd' | 'f' | 'g' | 'h' | 'k' | 'l' | 'm' | 'n' | 't'
        )
    {
        word.truncate(stem);
    }
}

const SPANISH: &[Rule] = &[
    (4, "o", ""),
    (4, "a", ""),
    (4, "e", ""),
    (4, "eses", "es"),
    (4, "ces", "z"),
    (4, "os", ""),
    (4, "as", ""),
    (4, "es", ""),
];

pub fn spanish(word: &str) -> String {
    folded_then(word, 4, SPANISH)
}

const ITALIAN: &[Rule] = &[
    (5, "ie", ""),
    (5, "he", ""),
    (5, "e", ""),
    (5, "hi", ""),
    (5, "ii", ""),
    (5, "i", ""),
    (5, "ia", ""),
    (5, "a", ""),
    (5, "io", ""),
    (5, "o", ""),
];

pub fn italian(word: &str) -> String {
    folded_then(word, 5, ITALIAN)
}

/// A word of more than `longer` letters without its accents, after the first of `rules` that fits.
fn folded_then(word: &str, longer: usize, rules: &[Rule]) -> String {
    let mut letters: Vec<char> = word.chars().collect();
    if letters.len() <= longer {
        return word.to_owned();
    }
    for c in &mut letters {
        *c = without_accent(*c);
    }
    apply(&mut letters, rules);
    letters.into_iter().collect()
}

const PORTUGUESE_PLURALS: &[Rule] = &[
    (4, "res", "r"),
    (4, "ses", "s"),
    (4, "les", "l"),
    (4, "zes", "z"),
    (3, "ns", "m"),
    (4, "eis", "el"),
    (4, "éis", "el"),
    (4, "ais", "al"),
    (4, "óis", "ol"),
    (4, "is", "il"),
    (3, "ões", "ão"),
    (3, "ães", "ão"),
    (6, "mente", ""),
    (3, "s", ""),
];

const PORTUGUESE_FEMININES: &[Rule] = &[
    (7, "inha", "inho"),
    (7, "iaca", "iaco"),
    (7, "eira", "eiro"),
    (6, "osa", "oso"),
    (6, "ica", "ico"),
    (6, "ida", "ido"),
    (6, "ada", "ado"),
    (6, "iva", "ivo"),
    (6, "ama", "amo"),
    (6, "ona", "ão"),
    (6, "ora", "or"),
    (6, "esa", "ês"),
    (6, "na", "no"),
];

pub fn portuguese(word: &str) -> String {
    let mut letters: Vec<char> = word.chars().collect();
    if letters.len() < 4 {
        return word.to_owned();
    }
    apply(&mut letters, PORTUGUESE_PLURALS);
    apply(&mut letters, PORTUGUESE_FEMININES);
    apply(&mut letters, &[(4, "e", ""), (4, "a", ""), (4, "o", "")]);
    letters
        .into_iter()
        .map(|c| match c {
            'ã' => 'a',
            'õ' => 'o',
            'ç' => 'c',
            _ => without_accent(c),
        })
        .collect()
}

const FRENCH_1: &[Rule] = &[
    (9, "issement", "ir"),
    (8, "issant", "ir"),
    (7, "ivement", "if"),
    (6, "ement", "e"),
    (11, "ficatrice", "fier"),
    (10, "ficateur", "fier"),
    (9, "catrice", "quer"),
    (8, "cateur", "quer"),
    (8, "atrice", "er"),
    (7, "ateur", "er"),
];

const FRENCH_2: &[Rule] = &[
    (5, "ième", ""),
    (7, "teuse", "ter"),
    (6, "teur", "ter"),
    (5, "euse", "eu"),
    (8, "ère", "er"),
    (7, "ive", "if"),
    (4, "folle", "fou"),
    (4, "molle", "mou"),
    (9, "nnelle", "n"),
    (9, "nnel", "n"),
];

const FRENCH_3: &[Rule] = &[
    (8, "esse", "e"),
    (7, "inage", "in"),
    (12, "ualisation", "uel"),
    (9, "isation", ""),
    (9, "isateur", ""),
    (8, "ation", ""),
    (8, "ition", ""),
];

pub fn french(word: &str) -> String {
    let mut word: Vec<char> = word.chars().collect();
    if without(&word, 5, "eaux").is_some() || !apply(&mut word, &[(5, "aux", "al")]) {
        apply(&mut word, &[(5, "x", "")]);
    }
    apply(&mut word, &[(3, "x", "")]);
    apply(&mut word, &[(3, "s", "")]);
    if !apply(&mut word, FRENCH_1) {
        apply(&mut word, &[(6, "trice", "teur")]);
        if !apply(&mut word, FRENCH_2) {
            apply(&mut word, &[(4, "ète", "et")]);
            apply(&mut word, &[(8, "ique", "")]);
            apply(&mut word, FRENCH_3);
        }
    }
    if word.len() > 4 {
        for c in &mut word {
            *c = without_french_accent(*c);
        }
        word.dedup_by(|a, b| a == b && a.is_alphabetic());
    }
    apply(&mut word, &[(4, "ie", "")]);
    if word.len() > 4 {
        word.pop_if(|c| *c == 'r');
        word.pop_if(|c| *c == 'e');
        word.pop_if(|c| *c == 'e');
        if let [.., before, last] = word[..]
            && before == last
            && last.is_alphabetic()
        {
            word.pop();
        }
    }
    word.into_iter().collect()
}

fn without_french_accent(c: char) -> char {
    match c {
        'à' | 'á' | 'â' => 'a',
        'ô' => 'o',
        'è' | 'é' | 'ê' => 'e',
        'ù' | 'û' => 'u',
        'î' => 'i',
        'ç' => 'c',
        _ => c,
    }
}

fn without_accent(c: char) -> char {
    match c {
        'à' | 'á' | 'â' | 'ä' => 'a',
        'ò' | 'ó' | 'ô' | 'ö' => 'o',
        'è' | 'é' | 'ê' | 'ë' => 'e',
        'ù' | 'ú' | 'û' | 'ü' => 'u',
        'ì' | 'í' | 'î' | 'ï' => 'i',
        _ => c,
    }
}

/// Follows the first of `rules` that fits `word`; whether one did.
fn apply(word: &mut Vec<char>, rules: &[Rule]) -> bool {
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
fn without(word: &[char], longer: usize, ending: &str) -> Option<usize> {
    let stem = word.len().checked_sub(ending.chars().count())?;
    (word.len() > longer && word[stem..].iter().copied().eq(ending.chars())).then_some(stem)
}
