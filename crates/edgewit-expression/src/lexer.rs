//! The words of an expression.

use crate::unread::{Cause, Unread, quoted};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Open,
    Close,
    Comma,
    Not,
    Flip,
    Times,
    Over,
    Rest,
    Plus,
    Minus,
    Left,
    Right,
    /// `>>>`, which fills with zeros.
    RightZeros,
    Less,
    AtMost,
    More,
    AtLeast,
    Same,
    Other,
    BitAnd,
    BitXor,
    BitOr,
    And,
    Or,
    Ask,
    Colon,
    /// A name with its members and indices: `doc['a'].value`.
    Name,
    Octal,
    Hex,
    Decimal,
    End,
    Unknown,
}

#[derive(Debug, Clone, Copy)]
pub struct Token<'a> {
    pub kind: Kind,
    pub text: &'a str,
    /// How many characters stand before it.
    pub at: usize,
    /// Its line from 1, and how many characters stand before it there.
    pub place: (usize, usize),
}

/// Those that start like another one come after it.
const SIGNS: [(&str, Kind); 26] = [
    (">>>", Kind::RightZeros),
    ("<<", Kind::Left),
    (">>", Kind::Right),
    ("<=", Kind::AtMost),
    (">=", Kind::AtLeast),
    ("==", Kind::Same),
    ("!=", Kind::Other),
    ("&&", Kind::And),
    ("||", Kind::Or),
    ("(", Kind::Open),
    (")", Kind::Close),
    (",", Kind::Comma),
    ("!", Kind::Not),
    ("~", Kind::Flip),
    ("*", Kind::Times),
    ("/", Kind::Over),
    ("%", Kind::Rest),
    ("+", Kind::Plus),
    ("-", Kind::Minus),
    ("<", Kind::Less),
    (">", Kind::More),
    ("&", Kind::BitAnd),
    ("^", Kind::BitXor),
    ("|", Kind::BitOr),
    ("?", Kind::Ask),
    (":", Kind::Colon),
];

/// The words of `source`, of which the last is its end or a character that starts no word, and what is wrong with that one.
pub fn words(source: &str) -> (Vec<Token<'_>>, Option<Unread>) {
    let mut words = Vec::new();
    let (mut rest, mut at, mut place) = (source, 0, (1, 0));
    loop {
        let blank = |c: char| matches!(c, ' ' | '\t' | '\n' | '\r');
        let start = rest.trim_start_matches(blank);
        pass(&rest[..rest.len() - start.len()], &mut at, &mut place);
        rest = start;
        let Some((kind, length)) = first(rest) else {
            let (kind, unread) = if rest.is_empty() {
                (Kind::End, None)
            } else {
                (Kind::Unknown, Some(unknown(rest, at, place)))
            };
            let text = "<EOF>";
            words.push(Token {
                kind,
                text,
                at,
                place,
            });
            return (words, unread);
        };
        let (text, after) = rest.split_at(length);
        words.push(Token {
            kind,
            text,
            at,
            place,
        });
        pass(text, &mut at, &mut place);
        rest = after;
    }
}

fn pass(text: &str, at: &mut usize, (line, column): &mut (usize, usize)) {
    for c in text.chars() {
        *at += 1;
        *column += 1;
        if c == '\n' {
            *line += 1;
            *column = 0;
        }
    }
}

fn unknown(rest: &str, at: usize, (line, column): (usize, usize)) -> Unread {
    // A sign of two characters is only missed at the second one.
    let length = if rest.starts_with(['=', '.']) { 2 } else { 1 };
    let shown: String = rest.chars().take(length).collect();
    let shown = quoted(&shown);
    Unread {
        why: format!("unexpected character {shown} on line ({line}) position ({column})"),
        at,
        cause: Cause::Lexer,
    }
}

/// The word at the start of `rest`, and how long it is.
fn first(rest: &str) -> Option<(Kind, usize)> {
    if let Some(length) = name(rest) {
        return Some((Kind::Name, length));
    }
    let sign = SIGNS.iter().find(|(sign, _)| rest.starts_with(sign));
    sign.map(|(sign, kind)| (*kind, sign.len()))
        .or_else(|| number(rest))
}

/// How long the start of `text` is that has only characters that `is_one`.
fn run(text: &str, is_one: impl Fn(char) -> bool) -> usize {
    text.find(|c| !is_one(c)).unwrap_or(text.len())
}

fn digits(text: &str) -> usize {
    run(text, |c| c.is_ascii_digit())
}

/// A whole number that does not start with a zero, unless it is one.
fn whole(text: &str) -> usize {
    if text.starts_with('0') {
        1
    } else {
        digits(text)
    }
}

fn number(rest: &str) -> Option<(Kind, usize)> {
    if let Some(hex) = rest.strip_prefix("0x").or_else(|| rest.strip_prefix("0X")) {
        let length = run(hex, |c| c.is_ascii_hexdigit());
        if length > 0 {
            return Some((Kind::Hex, 2 + length));
        }
    }
    if let Some(octal) = rest.strip_prefix('0') {
        let length = run(octal, |c| c.is_digit(8));
        if length > 0 {
            return Some((Kind::Octal, 1 + length));
        }
    }
    let whole = whole(rest);
    let fraction = rest[whole..].strip_prefix('.').map(digits);
    let mut length = whole + fraction.map_or(0, |digits| 1 + digits);
    if whole == 0 && fraction.unwrap_or(0) == 0 {
        return None;
    }
    if let Some(power) = rest[length..].strip_prefix(['e', 'E']) {
        let sign = usize::from(power.starts_with(['+', '-']));
        let digits = digits(&power[sign..]);
        if digits > 0 {
            length += 1 + sign + digits;
        }
    }
    Some((Kind::Decimal, length))
}

/// How long the name at the start of `rest` is, with all members and indices that are written without a space.
fn name(rest: &str) -> Option<usize> {
    let mut length = member(rest)?;
    while let Some(member) = rest[length..].strip_prefix('.').and_then(member) {
        length += 1 + member;
    }
    Some(length)
}

/// A name with its indices.
fn member(rest: &str) -> Option<usize> {
    let starts = |c: char| c.is_ascii_alphabetic() || matches!(c, '_' | '$');
    if !rest.starts_with(starts) {
        return None;
    }
    let mut length = run(rest, |c| starts(c) || c.is_ascii_digit());
    while let Some(index) = rest[length..].strip_prefix('[') {
        let inner = match index.chars().next() {
            Some(quote @ ('\'' | '"')) => text(&index[1..], quote).map(|length| 1 + length),
            _ => Some(whole(index)).filter(|length| *length > 0),
        };
        let Some(inner) = inner.filter(|inner| index[*inner..].starts_with(']')) else {
            break;
        };
        length += inner + 2;
    }
    Some(length)
}

/// How long a text is up to and with its closing `quote`. Only the quote and a backslash can stand behind a backslash.
fn text(rest: &str, quote: char) -> Option<usize> {
    let mut chars = rest.char_indices();
    while let Some((at, c)) = chars.next() {
        match c {
            '\\' => {
                chars.next().filter(|(_, c)| *c == quote || *c == '\\')?;
            }
            c if c == quote => return Some(at + 1),
            _ => {}
        }
    }
    None
}
