//! Java's patterns in the words of the crate that searches for them: Java's `\d`, `\w`, `\s`, `\b` and `\p{Alpha}` only
//! know the letters of ASCII, unless a flag asks for Unicode's.

use std::fmt::Write as _;

use super::check::{control, octal};

/// The letters of `\h`, and of `\v`.
const BLANK: &str = r" \t\u{A0}\u{1680}\u{180E}\u{2000}-\u{200A}\u{202F}\u{205F}\u{3000}";
const LINE_END: &str = r"\n\x0B\x0C\r\u{85}\u{2028}\u{2029}";

/// Java's names of ASCII's kinds of letters.
const KINDS: &[(&str, &str)] = &[
    ("Lower", "a-z"),
    ("Upper", "A-Z"),
    ("ASCII", r"\x00-\x7F"),
    ("Alpha", "a-zA-Z"),
    ("Digit", "0-9"),
    ("Alnum", "a-zA-Z0-9"),
    ("Punct", r"!-/:-@\[-`{-~"),
    ("Graph", "!-~"),
    ("Print", " -~"),
    ("Blank", r" \t"),
    ("Cntrl", r"\x00-\x1F\x7F"),
    ("XDigit", "0-9a-fA-F"),
    ("Space", r" \t\n\x0B\x0C\r"),
];

/// Whether `name` is one of Java's kinds of ASCII's letters.
pub(super) fn is_kind(name: &str) -> bool {
    KINDS.iter().any(|(kind, _)| *kind == name)
}

/// The flags that a pattern starts with, such as `im` for `(?im)a`, and what stands after them.
pub(super) fn inline(source: &str) -> (&str, &str) {
    let flags = source.strip_prefix("(?").and_then(|of| of.split_once(')'));
    flags
        .filter(|(flags, _)| flags.chars().all(|flag| flag.is_ascii_alphabetic()))
        .unwrap_or(("", source))
}

/// How Java reads a pattern.
#[derive(Clone, Copy)]
pub(super) struct Reading {
    /// With the flag `U`.
    pub is_unicode: bool,
    /// With the flag `m`.
    pub has_lines: bool,
    /// With the flag `u` or `U`, for cases of all letters.
    pub has_cases: bool,
    /// How many groups the pattern has.
    pub groups: usize,
}

/// `source` as the crate reads it.
pub(super) fn read(source: &str, reading: Reading) -> String {
    let Reading {
        has_lines,
        has_cases,
        ..
    } = reading;
    let (flags, mut rest) = inline(source);
    let mut to = String::with_capacity(source.len());
    // The crate has no `d` and `u`, and `U` means something else in it.
    let flags: String = flags
        .chars()
        .filter(|flag| "imsx".contains(*flag))
        .collect();
    if !flags.is_empty() {
        to = format!("(?{flags})");
    }
    let (mut classes, mut groups) = (0_usize, 0);
    while let Some(letter) = rest.chars().next() {
        rest = &rest[letter.len_utf8()..];
        match letter {
            '\\' if classes == 0 && rest.starts_with(|next| matches!(next, '1'..='9')) => {
                rest = again(rest, &mut to, groups, reading.groups);
            }
            '\\' => rest = escaped(rest, &mut to, reading.is_unicode, classes > 0),
            '(' if classes == 0 => {
                let name = rest.strip_prefix("?<");
                let is_group = !rest.starts_with('?')
                    || name.is_some_and(|name| !name.starts_with(['=', '!']));
                groups += usize::from(is_group);
                to.push('(');
            }
            '$' if classes == 0 && !has_lines => to.push_str(r"\Z"),
            '[' => {
                classes += 1;
                to.push('[');
                // Nothing before `&&` leaves what stands after it.
                rest = rest.strip_prefix("&&").unwrap_or(rest);
            }
            // Nor does nothing after it.
            '&' if classes > 0 && rest.starts_with("&]") => rest = &rest[1..],
            ']' => {
                classes = classes.saturating_sub(1);
                to.push(']');
            }
            _ if !has_cases && classes == 0 && !letter.is_ascii() => {
                to.push_str("(?-i:");
                to.push(letter);
                to.push(')');
            }
            _ => to.push(letter),
        }
    }
    to
}

/// Writes what the number of a group stands for, and gives what comes after it: as many digits as there are groups for
/// before it. A group that the pattern does not have matches nothing.
fn again<'a>(rest: &'a str, to: &mut String, before: usize, groups: usize) -> &'a str {
    let (mut number, mut end) = (0, 0);
    for digit in rest.chars().map_while(|letter| letter.to_digit(10)) {
        let more = number * 10 + usize::try_from(digit).unwrap_or(0);
        if end > 0 && more > before {
            break;
        }
        (number, end) = (more, end + 1);
    }
    if number > groups {
        to.push_str("(?!)");
    } else {
        let _ = write!(to, r"(?:\{number})");
    }
    &rest[end..]
}

/// A place between a letter of a word and something else, or the opposite of that: `after` a letter, or after none.
fn edge(after_none: &str, after: &str) -> String {
    let word = "[a-zA-Z0-9_]";
    format!("(?:(?<!{word}){after_none}{word})|(?<={word}){after}{word}))")
}

/// Writes what stands after a `\`, and gives what comes after that.
fn escaped<'a>(rest: &'a str, to: &mut String, is_unicode: bool, in_class: bool) -> &'a str {
    let Some(letter) = rest.chars().next() else {
        to.push('\\');
        return rest;
    };
    let after = &rest[letter.len_utf8()..];
    match letter {
        'Q' => {
            let (quoted, after) = after.split_once(r"\E").unwrap_or((after, ""));
            to.push_str(&fancy_regex::escape(quoted).replace(' ', "\\ "));
            return after;
        }
        'h' => {
            let _ = write!(to, "[{BLANK}]");
        }
        'H' => {
            let _ = write!(to, "[^{BLANK}]");
        }
        'v' => {
            let _ = write!(to, "[{LINE_END}]");
        }
        'V' => {
            let _ = write!(to, "[^{LINE_END}]");
        }
        '0' => {
            let digits = octal(after);
            let code = u32::from_str_radix(digits, 8).unwrap_or(0);
            let _ = write!(to, r"\x{{{code:X}}}");
            return &after[digits.len()..];
        }
        'c' => {
            if let Some(letter) = after.chars().next() {
                let _ = write!(to, r"\x{{{:X}}}", u32::from(control(letter)));
                return &after[letter.len_utf8()..];
            }
        }
        'R' if !in_class => {
            let _ = write!(to, r"(?:\r\n|[{LINE_END}])");
        }
        'e' => to.push_str(r"\x1B"),
        _ if is_unicode => {
            to.push('\\');
            to.push(letter);
        }
        'd' => to.push_str("[0-9]"),
        'D' => to.push_str("[^0-9]"),
        'w' => to.push_str("[a-zA-Z0-9_]"),
        'W' => to.push_str("[^a-zA-Z0-9_]"),
        's' => to.push_str(r"[ \t\n\x0B\x0C\r]"),
        'S' => to.push_str(r"[^ \t\n\x0B\x0C\r]"),
        'b' if !in_class => to.push_str(&edge("(?=", "(?!")),
        'B' if !in_class => to.push_str(&edge("(?!", "(?=")),
        'p' | 'P' => {
            let named = after.strip_prefix('{').and_then(|of| of.split_once('}'));
            let kind = named.and_then(|(name, after)| {
                let mut kinds = KINDS.iter();
                kinds
                    .find(|(kind, _)| *kind == name)
                    .map(|(_, of)| (of, after))
            });
            if let Some((letters, after)) = kind {
                to.push_str(if letter == 'p' { "[" } else { "[^" });
                to.push_str(letters);
                to.push(']');
                return after;
            }
            to.push('\\');
            to.push(letter);
        }
        _ => {
            to.push('\\');
            to.push(letter);
        }
    }
    after
}
