//! Light stemmers for Finnish, Hungarian, Norwegian, Russian and Swedish, as Lucene 10.6 has them. All but the Norwegian one are
//! Jacques Savoy's, under the BSD licence in `LICENSE` beside this file; that one is under the Apache licence 2.0, copyright The
//! Apache Software Foundation. <http://members.unine.ch/jacques.savoy/clef/>

use super::rules::{Endings, Rule, apply, is_vowel, strip, strip_after};

const FINNISH_CASES: &[Rule] = &[
    (8, "nnen", "s"),
    (8, "ntena", "s"),
    (8, "tten", ""),
    (8, "eiden", ""),
    (6, "neen", ""),
    (6, "niin", ""),
    (6, "seen", ""),
    (6, "teen", ""),
    (6, "inen", ""),
    (6, "han", ""),
    (6, "hen", ""),
    (6, "hin", ""),
    (6, "hon", ""),
    (6, "hun", ""),
    (6, "hyn", ""),
    (6, "den", "s"),
    (6, "ksen", "s"),
    (6, "ssa", ""),
    (6, "sta", ""),
    (6, "lla", ""),
    (6, "lta", ""),
    (6, "tta", ""),
    (6, "ksi", ""),
    (6, "lle", ""),
    (5, "na", ""),
    (5, "ne", ""),
    (5, "nei", ""),
    (4, "ja", ""),
    (4, "ta", ""),
    (4, "a", ""),
    (4, "an", ""),
    (4, "en", ""),
    (4, "in", ""),
    (4, "on", ""),
    (4, "un", ""),
    (4, "yn", ""),
    (4, "n", ""),
];

pub fn finnish(word: &str) -> String {
    let mut letters: Vec<char> = word.chars().collect();
    if letters.len() < 4 {
        return word.to_owned();
    }
    for c in &mut letters {
        *c = match c {
            'ä' | 'å' => 'a',
            'ö' => 'o',
            _ => *c,
        };
    }
    let word = &mut letters;
    while strip(word, &[(8, &["kin", "ko"])]) {}
    strip(word, &[(11, &["dellinen", "dellisuus"])]);
    if !strip(word, &[(5, &["lla", "tse", "sti", "ni"])]) {
        apply(word, &[(5, "aa", "a")]);
    }
    apply(word, FINNISH_CASES);
    apply(word, &[(5, "hde", "ksi")]);
    strip(
        word,
        &[(4, &["ei", "at"]), (3, &["t", "s", "j", "e", "a", "i"])],
    );
    strip(word, &[(8, &["e", "o", "u"])]);
    strip(word, &[(4, &["i"])]);
    if word.len() > 4 {
        word.dedup_by(|a, b| a == b && matches!(a, 'k' | 'p' | 't'));
    }
    letters.into_iter().collect()
}

pub fn hungarian(word: &str) -> String {
    let mut letters: Vec<char> = word
        .chars()
        .map(|c| match c {
            'á' => 'a',
            'ë' | 'é' => 'e',
            'í' => 'i',
            'ó' | 'ő' | 'õ' | 'ö' => 'o',
            'ú' | 'ű' | 'ũ' | 'û' | 'ü' => 'u',
            _ => c,
        })
        .collect();
    let word = &mut letters;
    hungarian_case(word);
    hungarian_possessive(word);
    if !strip(word, &[(4, &["ak", "ok", "ek"])]) {
        strip(word, &[(3, &["k"])]);
    }
    strip(word, &[(3, &["a", "e", "i", "o"])]);
    letters.into_iter().collect()
}

fn is_consonant(c: char) -> bool {
    !is_vowel(c)
}

fn hungarian_case(word: &mut Vec<char>) {
    const CASES: Endings = &[
        (6, &["kent"]),
        (
            5,
            &[
                "nak", "nek", "val", "vel", "ert", "rol", "ban", "ben", "bol", "nal", "nel", "hoz",
                "hez", "tol",
            ],
        ),
    ];
    const SHORTER: Endings = &[(
        4,
        &[
            "at", "et", "ot", "va", "ve", "ra", "re", "ba", "be", "ul", "ig",
        ],
    )];
    let _ = strip(word, CASES)
        || strip_doubled(word, 5, &["al", "el"])
        || strip(word, SHORTER)
        || strip_after(word, &[(4, &["on", "en"])], is_consonant)
        || strip(word, &[(4, &["t", "n"])])
        || strip_doubled(word, 4, &["a", "e"]);
}

/// Takes one of `endings` off a word of more than `longer` letters, and one of the two equal consonants before it.
fn strip_doubled(word: &mut Vec<char>, longer: usize, endings: &[&str]) -> bool {
    for ending in endings {
        if let Some(stem) = super::rules::without(word, longer, ending)
            && let [.., before, last] = word[..stem]
            && before == last
            && is_consonant(last)
        {
            word.truncate(stem - 1);
            return true;
        }
    }
    false
}

fn hungarian_possessive(word: &mut Vec<char>) {
    let _ = strip_after(word, &[(6, &["atok", "otok", "etek"])], is_consonant)
        || strip(word, &[(6, &["itek", "itok"])])
        || strip_after(word, &[(5, &["unk", "tok", "tek"])], is_consonant)
        || strip_after(word, &[(5, &["juk"])], is_vowel)
        || strip(word, &[(5, &["ink"])])
        || strip_after(
            word,
            &[(4, &["am", "em", "om", "ad", "ed", "od", "uk"])],
            is_consonant,
        )
        || strip_after(word, &[(4, &["nk", "ja", "je"])], is_vowel)
        || strip(word, &[(4, &["im", "id", "ik"])])
        || strip_after(word, &[(3, &["a", "e"])], is_consonant)
        || strip_after(word, &[(3, &["m", "d"])], is_vowel)
        || strip(word, &[(3, &["i"])]);
}

const RUSSIAN: Endings = &[
    (6, &["иями", "оями"]),
    (
        5,
        &[
            "иям", "иях", "оях", "ями", "оям", "оьв", "ами", "его", "ему", "ери", "ими", "ого",
            "ому", "ыми", "оев",
        ],
    ),
    (
        4,
        &[
            "ая", "яя", "ях", "юю", "ах", "ею", "их", "ия", "ию", "ьв", "ою", "ую", "ям", "ых",
            "ея", "ам", "ем", "ей", "ём", "ев", "ий", "им", "ое", "ой", "ом", "ов", "ые", "ый",
            "ым", "ми",
        ],
    ),
    (3, &["а", "е", "и", "о", "у", "й", "ы", "я", "ь"]),
];

pub fn russian(word: &str) -> String {
    let mut letters: Vec<char> = word.chars().collect();
    strip(&mut letters, RUSSIAN);
    apply(&mut letters, &[(3, "ь", ""), (3, "и", ""), (3, "нн", "н")]);
    letters.into_iter().collect()
}

const SWEDISH: Endings = &[
    (7, &["elser", "heten"]),
    (6, &["arne", "erna", "ande", "else", "aste", "orna", "aren"]),
    (5, &["are", "ast", "het"]),
    (4, &["ar", "er", "or", "en", "at", "te", "et"]),
    (3, &["t", "a", "e", "n"]),
];

pub fn swedish(word: &str) -> String {
    without_s_then(word, SWEDISH)
}

const BOKMAAL: Endings = &[
    (7, &["heter", "heten"]),
    (5, &["dom", "het"]),
    (7, &["elser", "elsen"]),
    (6, &["ende", "else", "este", "eren"]),
    (5, &["ere", "est", "ene"]),
    (4, &["er", "en", "et", "st", "te"]),
    (3, &["a", "e", "n"]),
];

pub fn bokmaal(word: &str) -> String {
    without_s_then(word, BOKMAAL)
}

const NYNORSK: Endings = &[
    (7, &["heita"]),
    (8, &["heiter", "leiken", "leikar"]),
    (5, &["dom"]),
    (6, &["heit", "semd", "leik"]),
    (7, &["elser", "elsen"]),
    (6, &["ande", "else", "aste", "aren"]),
    (5, &["are", "ast", "ene", "ane"]),
    (4, &["er", "en", "et", "ar", "te"]),
    (3, &["a", "e", "n"]),
];

pub fn nynorsk(word: &str) -> String {
    without_s_then(word, NYNORSK)
}

/// A word without the `-s` of a genitive, and then without one of `endings`.
pub(super) fn without_s_then(word: &str, endings: Endings) -> String {
    let mut letters: Vec<char> = word.chars().collect();
    strip(&mut letters, &[(4, &["s"])]);
    strip(&mut letters, endings);
    letters.into_iter().collect()
}
