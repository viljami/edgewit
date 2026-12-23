//! One spelling for letters and digits that a language writes in several ways, after Lucene 10.6: under the Apache licence 2.0, copyright The Apache Software Foundation.

use super::letters;

/// What a normalization filter replaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Normalization {
    /// `ArabicNormalizationFilter`: the forms of alef and yeh, teh marbuta, and vowel marks.
    Arabic,
    /// `BengaliNormalizationFilter`: letters that sound alike.
    Bengali,
    /// `DecimalDigitFilter`: the digits of other scripts become `0` to `9`.
    Digits,
    /// `GermanNormalizationFilter`: `ä` and `ae` become `a`, and so on; `ß` becomes `ss`.
    German,
    /// `HindiNormalizationFilter`: nukta, virama, and long vowels.
    Hindi,
    /// `IndicNormalizationFilter`: a letter written as several characters.
    Indic,
    /// `PersianNormalizationFilter`: Persian yeh, kaf and heh become the Arabic letters.
    Persian,
    /// `RomanianNormalizationFilter`: `ş` and `ţ` with a cedilla become `ș` and `ț` with a comma.
    Romanian,
    /// `ScandinavianNormalizationFilter`: see [`letters::scandinavian_normalization`].
    Scandinavian,
    /// `SerbianNormalizationFilter`: see [`letters::serbian_normalization`].
    Serbian,
    /// `SoraniNormalizationFilter`.
    Sorani,
    /// `ThaiNormalizationFilter`: see [`thai`].
    Thai,
}

impl Normalization {
    /// The normalization that OpenSearch has as the filter `name`. It has none for Romanian and Thai.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Some(match name {
            "arabic_normalization" => Self::Arabic,
            "bengali_normalization" => Self::Bengali,
            "decimal_digit" => Self::Digits,
            "german_normalization" => Self::German,
            "hindi_normalization" => Self::Hindi,
            "indic_normalization" => Self::Indic,
            "persian_normalization" => Self::Persian,
            "scandinavian_normalization" => Self::Scandinavian,
            "serbian_normalization" => Self::Serbian,
            "sorani_normalization" => Self::Sorani,
            _ => return None,
        })
    }

    #[must_use]
    pub fn normalize(self, word: &str) -> String {
        match self {
            Self::Arabic => word.chars().filter_map(arabic).collect(),
            Self::Bengali => bengali::normalize(word),
            Self::Digits => word.chars().map(digit).collect(),
            Self::German => german(word),
            Self::Hindi => hindi(word),
            Self::Indic => indic::normalize(word),
            Self::Persian => word.chars().filter_map(persian).collect(),
            Self::Romanian => word.replace('ş', "ș").replace('ţ', "ț"),
            Self::Scandinavian => letters::scandinavian_normalization(word),
            Self::Serbian => letters::serbian_normalization(word),
            Self::Sorani => sorani(word),
            Self::Thai => thai::normalize(word),
        }
    }
}

mod bengali;
mod indic;
pub(in crate::analysis) mod thai;

fn arabic(c: char) -> Option<char> {
    Some(match c {
        '\u{0622}' | '\u{0623}' | '\u{0625}' => '\u{0627}',
        '\u{0649}' => '\u{064A}',
        '\u{0629}' => '\u{0647}',
        '\u{0640}' | '\u{064B}'..='\u{0652}' => return None,
        _ => c,
    })
}

fn persian(c: char) -> Option<char> {
    Some(match c {
        '\u{06CC}' | '\u{06D2}' => '\u{064A}',
        '\u{06A9}' => '\u{0643}',
        '\u{06C0}' | '\u{06C1}' => '\u{0647}',
        '\u{0654}' => return None,
        _ => c,
    })
}

/// The characters of Unicode's decimal digits zero beyond ASCII; the nine after each are its one to nine.
const ZEROS: [u32; 67] = [
    0x0660, 0x06F0, 0x07C0, 0x0966, 0x09E6, 0x0A66, 0x0AE6, 0x0B66, 0x0BE6, 0x0C66, 0x0CE6, 0x0D66,
    0x0DE6, 0x0E50, 0x0ED0, 0x0F20, 0x1040, 0x1090, 0x17E0, 0x1810, 0x1946, 0x19D0, 0x1A80, 0x1A90,
    0x1B50, 0x1BB0, 0x1C40, 0x1C50, 0xA620, 0xA8D0, 0xA900, 0xA9D0, 0xA9F0, 0xAA50, 0xABF0, 0xFF10,
    0x104A0, 0x10D30, 0x11066, 0x110F0, 0x11136, 0x111D0, 0x112F0, 0x11450, 0x114D0, 0x11650,
    0x116C0, 0x11730, 0x118E0, 0x11950, 0x11C50, 0x11D50, 0x11DA0, 0x11F50, 0x16A60, 0x16AC0,
    0x16B50, 0x1D7CE, 0x1D7D8, 0x1D7E2, 0x1D7EC, 0x1D7F6, 0x1E140, 0x1E2F0, 0x1E4F0, 0x1E950,
    0x1FBF0,
];

fn digit(c: char) -> char {
    let code = u32::from(c);
    let zero = ZEROS[..ZEROS.partition_point(|zero| *zero <= code)].last();
    zero.and_then(|zero| char::from_digit(code - zero, 10))
        .unwrap_or(c)
}

fn sorani(word: &str) -> String {
    let mut out: Vec<char> = Vec::with_capacity(word.len());
    let mut letters = word.chars().peekable();
    while let Some(c) = letters.next() {
        match c {
            '\u{064A}' | '\u{0649}' => out.push('\u{06CC}'),
            '\u{0643}' => out.push('\u{06A9}'),
            '\u{200C}' => {
                if let Some(last) = out.last_mut().filter(|last| **last == '\u{0647}') {
                    *last = '\u{06D5}';
                }
            }
            '\u{0647}' if letters.peek().is_none() => out.push('\u{06D5}'),
            '\u{0629}' => out.push('\u{06D5}'),
            '\u{06BE}' => out.push('\u{0647}'),
            '\u{0631}' if out.is_empty() => out.push('\u{0695}'),
            '\u{0692}' => out.push('\u{0695}'),
            '\u{0640}' | '\u{064B}'..='\u{0652}' => {}
            _ if is_format(c) => {}
            _ => out.push(c),
        }
    }
    out.into_iter().collect()
}

/// Unicode's format characters (`Cf`) that a word can hold.
fn is_format(c: char) -> bool {
    matches!(u32::from(c),
        0x00AD | 0x0600..=0x0605 | 0x061C | 0x06DD | 0x070F | 0x0890..=0x0891 | 0x08E2 | 0x180E
        | 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x2064 | 0x2066..=0x206F | 0xFEFF
        | 0xFFF9..=0xFFFB)
}

fn hindi(word: &str) -> String {
    let mut out = String::with_capacity(word.len());
    let mut letters = word.chars().peekable();
    while let Some(c) = letters.next() {
        out.push(match c {
            '\u{0928}' if letters.next_if_eq(&'\u{094D}').is_some() => '\u{0902}',
            '\u{0901}' => '\u{0902}',
            '\u{0929}' => '\u{0928}',
            '\u{0931}' => '\u{0930}',
            '\u{0934}' => '\u{0933}',
            '\u{0958}' => '\u{0915}',
            '\u{0959}' => '\u{0916}',
            '\u{095A}' => '\u{0917}',
            '\u{095B}' => '\u{091C}',
            '\u{095C}' => '\u{0921}',
            '\u{095D}' => '\u{0922}',
            '\u{095E}' => '\u{092B}',
            '\u{095F}' => '\u{092F}',
            '\u{0945}' | '\u{0946}' | '\u{0948}' => '\u{0947}',
            '\u{0949}' | '\u{094A}' | '\u{094C}' => '\u{094B}',
            '\u{090D}' | '\u{090E}' | '\u{0910}' => '\u{090F}',
            '\u{0911}' | '\u{0912}' | '\u{0914}' => '\u{0913}',
            '\u{0972}' | '\u{0906}' => '\u{0905}',
            '\u{0908}' => '\u{0907}',
            '\u{090A}' => '\u{0909}',
            '\u{0960}' => '\u{090B}',
            '\u{0961}' => '\u{090C}',
            '\u{0940}' => '\u{093F}',
            '\u{0942}' => '\u{0941}',
            '\u{0944}' => '\u{0943}',
            '\u{0963}' => '\u{0962}',
            '\u{093C}' | '\u{094D}' | '\u{200C}' | '\u{200D}' => continue,
            _ => c,
        });
    }
    out
}

/// `word` with one spelling of the umlauts: `ä`, `ö`, `ü`, `ae`, `oe` and `ue` become `a`, `o` and `u`. An `ue` stays after
/// a vowel or a `q`, as in `Bauer` and `Quelle`.
fn german(word: &str) -> String {
    #[derive(PartialEq)]
    enum After {
        Vowel,
        /// `a`, `o`, or a `u` that an `e` may follow as part of an umlaut.
        Umlaut,
        Other,
    }
    let mut out = String::with_capacity(word.len());
    let mut after = After::Other;
    for c in word.chars() {
        if c == 'e' && after == After::Umlaut {
            after = After::Vowel;
            continue;
        }
        after = match c {
            'a' | 'o' => After::Umlaut,
            'u' if after == After::Other => After::Umlaut,
            'u' | 'e' | 'i' | 'q' | 'y' | 'ä' | 'ö' | 'ü' => After::Vowel,
            _ => After::Other,
        };
        match c {
            'ä' => out.push('a'),
            'ö' => out.push('o'),
            'ü' => out.push('u'),
            'ß' => out.push_str("ss"),
            _ => out.push(c),
        }
    }
    out
}
