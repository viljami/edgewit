//! Letters of the Indic scripts written as several characters, after Lucene 10.6: under the Apache licence 2.0, copyright The Apache Software Foundation.

/// The scripts, as bits, in the order of their blocks of 128 characters from U+0900.
const DEVANAGARI: u16 = 1 << 0;
const BENGALI: u16 = 1 << 1;
const GURMUKHI: u16 = 1 << 2;
const GUJARATI: u16 = 1 << 3;
const ORIYA: u16 = 1 << 4;
const TAMIL: u16 = 1 << 5;
const TELUGU: u16 = 1 << 6;
const KANNADA: u16 = 1 << 7;
const MALAYALAM: u16 = 1 << 8;

/// Stands for a zero width joiner, which is in no block.
const JOINER: u32 = 0xFF;

/// Two or three characters, by their place in their script's block, the letter they make, and the scripts that do so.
const LETTERS: [(u32, u32, Option<u32>, u32, u16); 72] = [
    (0x05, 0x3E, Some(0x45), 0x11, DEVANAGARI | GUJARATI),
    (0x05, 0x3E, Some(0x46), 0x12, DEVANAGARI),
    (0x05, 0x3E, Some(0x47), 0x13, DEVANAGARI | GUJARATI),
    (0x05, 0x3E, Some(0x48), 0x14, DEVANAGARI | GUJARATI),
    (
        0x05,
        0x3E,
        None,
        0x06,
        DEVANAGARI | BENGALI | GURMUKHI | GUJARATI | ORIYA,
    ),
    (0x05, 0x45, None, 0x72, DEVANAGARI),
    (0x05, 0x45, None, 0x0D, GUJARATI),
    (0x05, 0x46, None, 0x04, DEVANAGARI),
    (0x05, 0x47, None, 0x0F, GUJARATI),
    (0x05, 0x48, None, 0x10, GURMUKHI | GUJARATI),
    (0x05, 0x49, None, 0x11, DEVANAGARI | GUJARATI),
    (0x05, 0x4A, None, 0x12, DEVANAGARI),
    (0x05, 0x4B, None, 0x13, DEVANAGARI | GUJARATI),
    (0x05, 0x4C, None, 0x14, DEVANAGARI | GURMUKHI | GUJARATI),
    (0x06, 0x45, None, 0x11, DEVANAGARI | GUJARATI),
    (0x06, 0x46, None, 0x12, DEVANAGARI),
    (0x06, 0x47, None, 0x13, DEVANAGARI | GUJARATI),
    (0x06, 0x48, None, 0x14, DEVANAGARI | GUJARATI),
    (0x07, 0x57, None, 0x08, MALAYALAM),
    (0x09, 0x41, None, 0x0A, DEVANAGARI),
    (0x09, 0x57, None, 0x0A, TAMIL | MALAYALAM),
    (0x0E, 0x46, None, 0x10, MALAYALAM),
    (0x0F, 0x45, None, 0x0D, DEVANAGARI),
    (0x0F, 0x46, None, 0x0E, DEVANAGARI),
    (0x0F, 0x47, None, 0x10, DEVANAGARI),
    (0x0F, 0x57, None, 0x10, ORIYA),
    (0x12, 0x3E, None, 0x13, MALAYALAM),
    (0x12, 0x4C, None, 0x14, TELUGU | KANNADA),
    (0x12, 0x55, None, 0x13, TELUGU),
    (0x12, 0x57, None, 0x14, TAMIL | MALAYALAM),
    (0x13, 0x57, None, 0x14, ORIYA),
    (0x15, 0x3C, None, 0x58, DEVANAGARI),
    (0x16, 0x3C, None, 0x59, DEVANAGARI | GURMUKHI),
    (0x17, 0x3C, None, 0x5A, DEVANAGARI | GURMUKHI),
    (0x1C, 0x3C, None, 0x5B, DEVANAGARI | GURMUKHI),
    (0x21, 0x3C, None, 0x5C, DEVANAGARI | BENGALI | ORIYA),
    (0x22, 0x3C, None, 0x5D, DEVANAGARI | BENGALI | ORIYA),
    (0x23, 0x4D, Some(JOINER), 0x7A, MALAYALAM),
    (0x24, 0x4D, Some(JOINER), 0x4E, BENGALI),
    (0x28, 0x3C, None, 0x29, DEVANAGARI),
    (0x28, 0x4D, Some(JOINER), 0x7B, MALAYALAM),
    (0x2B, 0x3C, None, 0x5E, DEVANAGARI | GURMUKHI),
    (0x2F, 0x3C, None, 0x5F, DEVANAGARI | BENGALI),
    (0x2C, 0x41, Some(0x41), 0x0B, TELUGU),
    (0x30, 0x3C, None, 0x31, DEVANAGARI),
    (0x30, 0x4D, Some(JOINER), 0x7C, MALAYALAM),
    (0x32, 0x4D, Some(JOINER), 0x7D, MALAYALAM),
    (0x33, 0x3C, None, 0x34, DEVANAGARI),
    (0x33, 0x4D, Some(JOINER), 0x7E, MALAYALAM),
    (0x35, 0x41, None, 0x2E, TELUGU),
    (0x3E, 0x45, None, 0x49, DEVANAGARI | GUJARATI),
    (0x3E, 0x46, None, 0x4A, DEVANAGARI),
    (0x3E, 0x47, None, 0x4B, DEVANAGARI | GUJARATI),
    (0x3E, 0x48, None, 0x4C, DEVANAGARI | GUJARATI),
    (0x3F, 0x55, None, 0x40, KANNADA),
    (0x41, 0x41, None, 0x42, GURMUKHI),
    (0x46, 0x3E, None, 0x4A, TAMIL | MALAYALAM),
    (0x46, 0x42, Some(0x55), 0x4B, KANNADA),
    (0x46, 0x42, None, 0x4A, KANNADA),
    (0x46, 0x46, None, 0x48, MALAYALAM),
    (0x46, 0x55, None, 0x47, TELUGU | KANNADA),
    (0x46, 0x56, None, 0x48, TELUGU | KANNADA),
    (0x46, 0x57, None, 0x4C, TAMIL | MALAYALAM),
    (0x47, 0x3E, None, 0x4B, BENGALI | ORIYA | TAMIL | MALAYALAM),
    (0x47, 0x57, None, 0x4C, BENGALI | ORIYA),
    (0x4A, 0x55, None, 0x4B, KANNADA),
    (0x72, 0x3F, None, 0x07, GURMUKHI),
    (0x72, 0x40, None, 0x08, GURMUKHI),
    (0x72, 0x47, None, 0x0F, GURMUKHI),
    (0x73, 0x41, None, 0x09, GURMUKHI),
    (0x73, 0x42, None, 0x0A, GURMUKHI),
    (0x73, 0x4B, None, 0x13, GURMUKHI),
];

pub fn normalize(word: &str) -> String {
    let mut word: Vec<char> = word.chars().collect();
    for at in 0..word.len() {
        if let Some((letter, length)) = word.get(at..).and_then(compose) {
            word.splice(at..at + length, [letter]);
        }
    }
    word.into_iter().collect()
}

/// The letter that the first characters of `text` make, and how many they are.
fn compose(text: &[char]) -> Option<(char, usize)> {
    let first = u32::from(*text.first()?);
    let base = first & !0x7F;
    let script = 1_u16.checked_shl(first.checked_sub(0x0900)? / 0x80)?;
    let place = |at: usize| {
        let code = u32::from(*text.get(at)?);
        match code {
            0x200D if at == 2 => Some(JOINER),
            _ => (code & !0x7F == base).then(|| code - base),
        }
    };
    let (first, second, third) = (first - base, place(1)?, place(2));
    LETTERS
        .iter()
        .find(|(one, two, three, _, scripts)| {
            (*one, *two) == (first, second)
                && scripts & script != 0
                && (three.is_none() || *three == third)
        })
        .and_then(|(_, _, three, letter, _)| {
            Some((
                char::from_u32(base + letter)?,
                2 + usize::from(three.is_some()),
            ))
        })
}
