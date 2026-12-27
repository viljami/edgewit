//! The rules for sentences.

use icu_properties::props::GeneralCategory as Category;

use super::{Kind, Rules, Units, before, classes::category};

pub(super) const RULES: Rules = Rules {
    class,
    rows: ROWS,
    start,
};

/// The classes of characters, in the order of the columns of the tables.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    Other,
    Space,
    /// Ends a sentence whatever follows: `!`, `?`, and the full stop of Chinese and Japanese.
    Stop,
    Quote,
    Close,
    Digit,
    /// A full stop, which ends one before a space and a letter that is not small.
    Point,
    /// A capital letter, or one of a script without them.
    Letter,
    Small,
    Danda,
    Paragraph,
    Open,
    Comma,
    /// An accent and the like, which belongs to the character before it.
    Mark,
}

/// What follows a character. The last state is that of a paragraph's end.
const ROWS: &[(Kind, &[u8])] = &[
    // Within a sentence.
    (Kind::Ends, b"aabaaaeaadkaaa"),
    // After `!`, and the spaces after it.
    (Kind::Ends, b".cbbb.b...k..b"),
    (Kind::Ends, b".c........k..c"),
    // After a danda.
    (Kind::Ends, b".d...........d"),
    // After a full stop; then after what may start a sentence, one space, more spaces, a quote, and what may start a
    // sentence after the last two.
    (Kind::Marks, b"fgbieaeaafkfae"),
    (Kind::Waits, b"fabfaae!!fkfaf"),
    (Kind::Marks, b"fhbfaae!afkfag"),
    (Kind::Marks, b"jhbjaae!!jkjah"),
    (Kind::Marks, b"jgbieae!!jkjai"),
    (Kind::Waits, b"f..f...!!f.f.j"),
    (Kind::Ends, b".............k"),
];

/// What precedes one, read towards the start of the text; `.` ends the search for a place to read from.
const BACK: &[&[u8]] = &[
    b"afgahcgdcabada",
    b"abbbbcbdca.ddb",
    b"aigcjcbdcabcdc",
    b"ab.bbcbdca.ddd",
    b"abbbbcbdcabdde",
    b"afghhcgdcabddf",
    b".............g",
    b"abghhcgdcabddh",
    b"aigjjcbdcabddi",
    b"abgjjcbdcabddj",
];

/// Where to begin reading [`BACK`].
const NOTHING_READ: usize = 4;

fn class_of(c: char) -> Class {
    match c {
        '\t' | '\n' | '\u{c}' | '\r' => return Class::Space,
        '!' | '?' | '。' | '！' | '？' => return Class::Stop,
        '"' | '\'' => return Class::Quote,
        '.' | '．' => return Class::Point,
        ',' => return Class::Comma,
        '\u{964}' | '\u{965}' => return Class::Danda,
        _ => {}
    }
    match category(c) {
        Category::SpaceSeparator | Category::LineSeparator => Class::Space,
        Category::ParagraphSeparator => Class::Paragraph,
        Category::OpenPunctuation | Category::InitialPunctuation => Class::Open,
        Category::ClosePunctuation | Category::FinalPunctuation => Class::Close,
        Category::DecimalNumber | Category::LetterNumber | Category::OtherNumber => Class::Digit,
        Category::LowercaseLetter => Class::Small,
        Category::UppercaseLetter
        | Category::TitlecaseLetter
        | Category::ModifierLetter
        | Category::OtherLetter => Class::Letter,
        Category::NonspacingMark | Category::EnclosingMark | Category::Format => Class::Mark,
        _ => Class::Other,
    }
}

fn class(c: char) -> usize {
    class_of(c) as usize
}

/// Where to begin reading to find the breaks around `offset`. As in Java, it need not be a break itself: `. -` has none
/// before the dash when the text is read from its start, and one when it is read from here.
fn start(text: &Units, offset: usize) -> usize {
    let (mut at, mut state) = (offset, NOTHING_READ);
    let mut last = Class::Other;
    while let Some(c) = before(text, at) {
        let class = class_of(c);
        let next = BACK[state][class as usize];
        let from = at - c.len_utf16();
        if next == b'.' {
            return match from {
                0 => 0,
                _ if last == Class::Mark => from,
                _ => at,
            };
        }
        state = usize::from(next - b'a');
        (at, last) = (from, class);
    }
    0
}
