//! Snowball's German stemmer as Lucene 10.6 has it: under the BSD licence, copyright Martin Porter and Richard Boulton.
//! The present one also takes `-et`, `-erin` and the `n` of `-ln` off a word.

pub fn stem(word: &str) -> String {
    let mut letters = respell(word);
    let (first, second) = regions(&letters);
    inflection(&mut letters, first);
    comparison(&mut letters, first);
    derivation(&mut letters, first, second);
    letters
        .into_iter()
        .map(|c| match c {
            'U' | 'ü' => 'u',
            'Y' => 'y',
            'ä' => 'a',
            'ö' => 'o',
            _ => c,
        })
        .collect()
}

/// The letters of `word`: `U` and `Y` for those between vowels, which are consonants, `ss` for `ß`, and an umlaut for
/// `ae`, `oe` and `ue`.
fn respell(word: &str) -> Vec<char> {
    let mut letters: Vec<char> = word.chars().collect();
    for at in 1..letters.len().saturating_sub(1) {
        if is_vowel(letters[at - 1]) && is_vowel(letters[at + 1]) {
            match letters[at] {
                'u' => letters[at] = 'U',
                'y' => letters[at] = 'Y',
                _ => {}
            }
        }
    }
    let mut spelled = Vec::with_capacity(letters.len() + 1);
    let mut rest = letters.as_slice();
    while let Some((&c, after)) = rest.split_first() {
        let (written, read): (&[char], usize) = match (c, after.first()) {
            ('ß', _) => (&['s', 's'], 1),
            ('a', Some('e')) => (&['ä'], 2),
            ('o', Some('e')) => (&['ö'], 2),
            ('u', Some('e')) => (&['ü'], 2),
            ('q', Some('u')) => (&['q', 'u'], 2),
            _ => (&rest[..1], 1),
        };
        spelled.extend(written);
        rest = &rest[read..];
    }
    spelled
}

/// Where the endings may start: after the first consonant that follows a vowel, but not in the first three letters, and
/// after the next such consonant.
fn regions(letters: &[char]) -> (usize, usize) {
    let after = |from: usize| {
        let vowel = from + letters[from..].iter().position(|c| is_vowel(*c))?;
        let consonant = letters[vowel..].iter().position(|c| !is_vowel(*c))?;
        Some(vowel + consonant + 1)
    };
    let end = letters.len();
    if end < 3 {
        return (end, end);
    }
    let first = after(0).unwrap_or(end);
    (first.max(3), after(first).unwrap_or(end))
}

/// Takes off the first of `endings` that `letters` has, if it starts at `from` or later and `allowed` takes what is
/// before it.
fn cut(
    letters: &mut Vec<char>,
    endings: &[&str],
    from: usize,
    allowed: impl Fn(&str, &[char]) -> bool,
) -> Option<usize> {
    let (at, ending) = endings
        .iter()
        .enumerate()
        .find_map(|(at, ending)| ends_with(letters, ending).then_some((at, *ending)))?;
    let start = letters.len() - ending.chars().count();
    if start < from || !allowed(ending, &letters[..start]) {
        return None;
    }
    letters.truncate(start);
    Some(at)
}

fn inflection(letters: &mut Vec<char>, first: usize) {
    const ENDINGS: [&str; 7] = ["ern", "em", "er", "en", "es", "e", "s"];
    let found = cut(letters, &ENDINGS, first, |ending, before| match ending {
        "em" => !ends_with(before, "syst"),
        "s" => before.last().is_some_and(|c| "bdfghklmnrt".contains(*c)),
        _ => true,
    });
    if matches!(found, Some(3..=5)) && ends_with(letters, "niss") {
        letters.pop();
    }
}

fn comparison(letters: &mut Vec<char>, first: usize) {
    cut(
        letters,
        &["est", "en", "er", "st"],
        first,
        |ending, before| {
            ending != "st"
                || (before.len() > 3 && before.last().is_some_and(|c| "bdfghklmnt".contains(*c)))
        },
    );
}

fn derivation(letters: &mut Vec<char>, first: usize, second: usize) {
    const ENDINGS: [&str; 8] = ["isch", "lich", "heit", "keit", "end", "ung", "ig", "ik"];
    let not_after_e = |before: &[char]| before.last() != Some(&'e');
    let found = cut(letters, &ENDINGS, second, |ending, before| {
        !matches!(ending, "isch" | "ig" | "ik") || not_after_e(before)
    });
    match found.map(|at| ENDINGS[at]) {
        Some("lich" | "heit") => cut(letters, &["er", "en"], first, |_, _| true),
        Some("keit") => cut(letters, &["lich", "ig"], second, |_, _| true),
        Some("end" | "ung") => cut(letters, &["ig"], second, |_, before| not_after_e(before)),
        _ => None,
    };
}

fn ends_with(letters: &[char], ending: &str) -> bool {
    letters
        .iter()
        .rev()
        .copied()
        .zip(ending.chars().rev())
        .filter(|(letter, wanted)| letter == wanted)
        .count()
        == ending.chars().count()
}

fn is_vowel(c: char) -> bool {
    matches!(c, 'a' | 'e' | 'i' | 'o' | 'u' | 'y' | 'ä' | 'ö' | 'ü')
}
