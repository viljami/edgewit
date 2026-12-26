//! The rules for words.

use icu_properties::props::GeneralCategory as Category;

use super::{Kind, Rules, Units, before, classes::category};

pub(super) const RULES: Rules = Rules {
    class,
    rows: ROWS,
    start,
};

/// The classes of characters, in the order of the columns of the table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    Control,
    Space,
    Line,
    Return,
    Other,
    /// Joins letters, and digits: `rock'n'roll`.
    Quote,
    Currency,
    Percent,
    Comma,
    Dash,
    Point,
    Digit,
    Letter,
    SoftHyphen,
    /// An accent and the like, which belongs to the character before it.
    Mark,
    /// Takes no part.
    Ignored,
    Danda,
    Kanji,
    Hiragana,
    Voiced,
    /// Lengthens either of the two kana.
    Long,
    Katakana,
}

/// What follows a character. The first state is the start of a part.
const ROWS: &[(Kind, &[u8])] = &[
    (Kind::Ends, b"bcbdeefeeefghbbaeijklm"),
    // A control character or the end of a line; spaces; the first half of a line's end; another character.
    (Kind::Ends, b"...............b......"),
    (Kind::Ends, b".cbd..........cc...c.."),
    (Kind::Ends, b"..b............d......"),
    (Kind::Ends, b"..............ee...e.."),
    // A currency sign, a number, letters.
    (Kind::Ends, b"...........g..ef...e.."),
    (Kind::Ends, b".....n.bn.ngh.gg...g.."),
    (Kind::Ends, b".....o...ooghohhp..h.."),
    // Kanji and kana.
    (Kind::Ends, b"..............ei.q.e.."),
    (Kind::Ends, b"..............ej..rjr."),
    (Kind::Ends, b"...............k..rkks"),
    (Kind::Ends, b"..............el..rlks"),
    (Kind::Ends, b"..............em...mss"),
    // What joins two digits, and two letters.
    (Kind::Waits, b"...........g...n......"),
    (Kind::Waits, b"............h..o......"),
    // Letters and a danda; words of kanji and kana.
    (Kind::Ends, b"...........g...p......"),
    (Kind::Ends, b"...............q.q...."),
    (Kind::Ends, b"...............r..rrr."),
    (Kind::Ends, b"...............s...sss"),
];

fn class_of(c: char) -> Class {
    match c {
        '\t' => return Class::Space,
        '\n' | '\u{c}' => return Class::Line,
        '\r' => return Class::Return,
        '"' | '\'' => return Class::Quote,
        '#' => return Class::Currency,
        '%' | '&' | '¢' | '\u{66a}' | '‰' | '‱' => return Class::Percent,
        ',' | '\u{66b}' => return Class::Comma,
        '.' => return Class::Point,
        '\u{2027}' => return Class::Dash,
        '\u{ad}' => return Class::SoftHyphen,
        '\u{964}' | '\u{965}' => return Class::Danda,
        '\u{3099}' | '\u{309a}' => return Class::Voiced,
        '\u{309b}' | '\u{309c}' | '・' | 'ー' => return Class::Long,
        '々' | '\u{4e00}'..='\u{9fa5}' | '\u{f900}'..='\u{fa2d}' => return Class::Kanji,
        '\u{3041}'..='\u{3094}' | 'ゝ' | 'ゞ' => return Class::Hiragana,
        '\u{30a1}'..='\u{30fa}' | 'ヽ' | 'ヾ' => return Class::Katakana,
        _ => {}
    }
    match category(c) {
        Category::Control => Class::Control,
        Category::SpaceSeparator => Class::Space,
        Category::LineSeparator | Category::ParagraphSeparator => Class::Line,
        Category::DecimalNumber | Category::LetterNumber | Category::OtherNumber => Class::Digit,
        Category::UppercaseLetter
        | Category::LowercaseLetter
        | Category::TitlecaseLetter
        | Category::ModifierLetter
        | Category::OtherLetter
        | Category::SpacingMark => Class::Letter,
        Category::NonspacingMark | Category::EnclosingMark => Class::Mark,
        Category::Format => Class::Ignored,
        Category::DashPunctuation | Category::ConnectorPunctuation => Class::Dash,
        Category::CurrencySymbol => Class::Currency,
        _ => Class::Other,
    }
}

fn class(c: char) -> usize {
    class_of(c) as usize
}

/// The end of the last space or sign before `offset`: a word begins after it whatever came before.
fn start(text: &Units, offset: usize) -> usize {
    let mut at = offset;
    while let Some(c) = before(text, at) {
        if at < offset && matches!(class_of(c), Class::Space | Class::Other) && !joins(text, at) {
            return at;
        }
        at -= c.len_utf16();
    }
    0
}

/// Whether what is at `at` belongs to what is before it.
fn joins(text: &Units, at: usize) -> bool {
    let class = super::after(text, at).map(class_of);
    matches!(
        class,
        Some(
            Class::Space
                | Class::Line
                | Class::Return
                | Class::Mark
                | Class::Ignored
                | Class::Voiced
        )
    )
}
