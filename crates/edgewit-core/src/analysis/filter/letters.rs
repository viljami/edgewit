//! Filters that change the letters of a token one by one, as Lucene 10.6 does.

use std::{borrow::Cow, collections::HashMap, sync::LazyLock};

use fancy_regex::{Captures, Regex};

/// Lucene's `LowerCaseFilter`: each char to its one-char lower case, as Java's `Character.toLowerCase` maps it.
#[must_use]
pub fn lowercase(word: &str) -> String {
    word.chars()
        .map(|c| c.to_lowercase().next().unwrap_or(c))
        .collect()
}

/// Lucene's `UpperCaseFilter`: each char to its upper case, as Java's `Character.toUpperCase` maps it: a char whose
/// upper case is more than one char, such as `ß`, stays as it is.
#[must_use]
pub fn uppercase(word: &str) -> String {
    word.chars()
        .map(|c| {
            let mut upper = c.to_uppercase();
            match (upper.next(), upper.next()) {
                (Some(one), None) => one,
                _ => c,
            }
        })
        .collect()
}

/// Lucene's `TruncateTokenFilter`: the first `length` UTF-16 units. Lucene writes half of a character as `U+FFFD`.
#[must_use]
pub fn truncate(word: &str, length: usize) -> String {
    let units: Vec<u16> = word.encode_utf16().take(length).collect();
    String::from_utf16_lossy(&units)
}

/// `IrishLowerCaseFilter`: lower case, with a hyphen after the `n` or `t` that Irish puts before a capital vowel:
/// `nAthair` is `n-athair`.
#[must_use]
pub fn irish_lowercase(word: &str) -> String {
    let mut chars = word.chars();
    match (chars.next(), chars.next()) {
        (
            Some(prefix @ ('n' | 't')),
            Some('A' | 'E' | 'I' | 'O' | 'U' | 'Á' | 'É' | 'Í' | 'Ó' | 'Ú'),
        ) => format!("{prefix}-{}", lowercase(&word[1..])),
        _ => lowercase(word),
    }
}

/// `TurkishLowerCaseFilter`: lower case, where `I` becomes `ı`, and `İ` and an `I` with a combining dot become `i`.
pub fn turkish_lowercase(word: &str) -> String {
    static WITH_DOT: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(r"I(\p{Mn}*\x{307}\p{Mn}*)").ok());
    let dotted = WITH_DOT.as_ref().map_or(Cow::Borrowed(word), |with_dot| {
        with_dot.replace_all(word, |found: &Captures<'_, str>| {
            format!("i{}", found[1].replace('\u{307}', ""))
        })
    });
    lowercase(&dotted.replace('I', "ı"))
}

/// `GreekLowerCaseFilter`: lower case without accents, and with one form of sigma.
#[must_use]
pub fn greek_lowercase(c: char) -> char {
    match c {
        'ς' => 'σ',
        'Ά' | 'ά' => 'α',
        'Έ' | 'έ' => 'ε',
        'Ή' | 'ή' => 'η',
        'Ί' | 'Ϊ' | 'ί' | 'ϊ' | 'ΐ' => 'ι',
        'Ύ' | 'Ϋ' | 'ύ' | 'ϋ' | 'ΰ' => 'υ',
        'Ό' | 'ό' => 'ο',
        'Ώ' | 'ώ' => 'ω',
        _ => c.to_lowercase().next().unwrap_or(c),
    }
}

/// `ASCIIFoldingFilter`: letters, digits and signs as the ASCII ones they look like. The table is Lucene's, under the
/// Apache licence 2.0: a line has what a character becomes, and the characters.
pub fn ascii(word: &str) -> String {
    static TABLE: LazyLock<HashMap<char, &'static str>> = LazyLock::new(|| {
        include_str!("ascii.txt")
            .lines()
            .filter_map(|line| line.split_once(' '))
            .flat_map(|(ascii, from)| from.chars().map(move |c| (c, ascii)))
            .collect()
    });
    let mut out = String::with_capacity(word.len());
    for c in word.chars() {
        match TABLE.get(&c) {
            Some(ascii) if !c.is_ascii() => out.push_str(ascii),
            _ => out.push(c),
        }
    }
    out
}

/// `ScandinavianNormalizationFilter`: one spelling for the letters `å`, `æ` and `ø`, which are also written `ä`, `ö`,
/// `aa`, `ae`, `ao`, `oe` and `oo`.
#[must_use]
pub fn scandinavian_normalization(word: &str) -> String {
    scandinavian(word, |first, second| match (first, second) {
        ('ä', _) => Some(('æ', false)),
        ('Ä', _) => Some(('Æ', false)),
        ('ö', _) => Some(('ø', false)),
        ('Ö', _) => Some(('Ø', false)),
        ('a', Some('a' | 'A' | 'o' | 'O')) => Some(('å', true)),
        ('A', Some('a' | 'A' | 'o' | 'O')) => Some(('Å', true)),
        ('a', Some('e' | 'E')) => Some(('æ', true)),
        ('A', Some('e' | 'E')) => Some(('Æ', true)),
        ('o', Some('e' | 'E' | 'o' | 'O')) => Some(('ø', true)),
        ('O', Some('e' | 'E' | 'o' | 'O')) => Some(('Ø', true)),
        _ => None,
    })
}

/// `ScandinavianFoldingFilter`: `å`, `ä` and `æ` become `a`, `ö` and `ø` become `o`, and of two vowels that stand for
/// one of them the first stays.
#[must_use]
pub fn scandinavian_folding(word: &str) -> String {
    scandinavian(word, |first, second| match (first, second) {
        ('å' | 'ä' | 'æ', _) => Some(('a', false)),
        ('Å' | 'Ä' | 'Æ', _) => Some(('A', false)),
        ('ö' | 'ø', _) => Some(('o', false)),
        ('Ö' | 'Ø', _) => Some(('O', false)),
        ('a' | 'A', Some('a' | 'A' | 'e' | 'E' | 'o' | 'O'))
        | ('o' | 'O', Some('e' | 'E' | 'o' | 'O')) => Some((first, true)),
        _ => None,
    })
}

/// `word` with `one` applied to each letter and the letter after it: what the letter becomes, and whether the one after
/// it goes.
fn scandinavian(word: &str, one: fn(char, Option<char>) -> Option<(char, bool)>) -> String {
    let mut out = String::with_capacity(word.len());
    let mut chars = word.chars().peekable();
    while let Some(c) = chars.next() {
        let (c, takes_next) = one(c, chars.peek().copied()).unwrap_or((c, false));
        out.push(c);
        if takes_next {
            chars.next();
        }
    }
    out
}

/// `SerbianNormalizationFilter`: Cyrillic as Latin letters, without their marks.
#[must_use]
pub fn serbian_normalization(word: &str) -> String {
    let mut out = String::with_capacity(word.len());
    for c in word.chars() {
        match c {
            'а' => out.push('a'),
            'б' => out.push('b'),
            'в' => out.push('v'),
            'г' => out.push('g'),
            'д' => out.push('d'),
            'ђ' | 'đ' => out.push_str("dj"),
            'е' => out.push('e'),
            'ж' | 'з' | 'ž' => out.push('z'),
            'и' => out.push('i'),
            'ј' => out.push('j'),
            'к' => out.push('k'),
            'л' => out.push('l'),
            'љ' => out.push_str("lj"),
            'м' => out.push('m'),
            'н' => out.push('n'),
            'њ' => out.push_str("nj"),
            'о' => out.push('o'),
            'п' => out.push('p'),
            'р' => out.push('r'),
            'с' | 'ш' | 'š' => out.push('s'),
            'т' => out.push('t'),
            'ћ' | 'ц' | 'ч' | 'č' | 'ć' => out.push('c'),
            'у' => out.push('u'),
            'ф' => out.push('f'),
            'х' => out.push('h'),
            'џ' => out.push_str("dz"),
            _ => out.push(c),
        }
    }
    out
}
