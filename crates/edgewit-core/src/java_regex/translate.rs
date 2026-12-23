//! Java's syntax in that of `fancy-regex`.

use std::fmt::Write as _;

use crate::error::IndexError;

/// What an escape stands for: `(escape, members of the class)`. The upper-case escape is its negation.
const CLASSES: [(char, &str); 5] = [
    ('d', "0-9"),
    ('w', "0-9A-Za-z_"),
    ('s', "\\t\\n\\x0B\\f\\r "),
    (
        'h',
        "\\t \\u{A0}\\u{1680}\\u{180E}\\u{2000}-\\u{200A}\\u{202F}\\u{205F}\\u{3000}",
    ),
    ('v', "\\n\\x0B\\f\\r\\u{85}\\u{2028}\\u{2029}"),
];

/// Java's POSIX classes, which are ASCII only.
const POSIX: [(&str, &str); 13] = [
    ("Lower", "a-z"),
    ("Upper", "A-Z"),
    ("ASCII", "\\x00-\\x7F"),
    ("Alpha", "A-Za-z"),
    ("Digit", "0-9"),
    ("Alnum", "0-9A-Za-z"),
    ("Punct", "!-/:-@\\[-`{-~"),
    ("Graph", "!-~"),
    ("Print", " -~"),
    ("Blank", " \\t"),
    ("Cntrl", "\\x00-\\x1F\\x7F"),
    ("XDigit", "0-9A-Fa-f"),
    ("Space", "\\t\\n\\x0B\\f\\r "),
];

/// A flag of Java's, which `(?i)` and its like turn on and off inside an expression.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flag {
    /// `CASE_INSENSITIVE`, which is for ASCII letters.
    Insensitive = 1,
    /// `UNICODE_CASE`, which makes it for all letters.
    UnicodeCase = 2,
    /// `MULTILINE`: `^` and `$` are at every line.
    Lines = 4,
    /// `DOTALL`: `.` is a line end too.
    All = 8,
    /// `COMMENTS`: spaces and what follows a `#` are no part of the expression.
    Comments = 16,
    /// `UNIX_LINES`: only `\n` ends a line.
    Unix = 32,
}

impl Flag {
    /// The flag that `letter` turns on.
    fn of(letter: char) -> Option<Self> {
        match letter {
            'i' => Some(Self::Insensitive),
            'u' => Some(Self::UnicodeCase),
            'm' => Some(Self::Lines),
            's' => Some(Self::All),
            'x' => Some(Self::Comments),
            'd' => Some(Self::Unix),
            _ => None,
        }
    }
}

/// The flags that are on.
#[derive(Debug, Clone, Copy, Default)]
pub struct Flags(u8);

impl Flags {
    pub fn set(&mut self, flag: Flag, on: bool) {
        if on {
            self.0 |= flag as u8;
        } else {
            self.0 &= !(flag as u8);
        }
    }

    #[must_use]
    pub fn has(self, flag: Flag) -> bool {
        self.0 & flag as u8 != 0
    }

    /// `letters`, such as `im-s`, on top of these flags.
    fn with(mut self, letters: &str) -> Result<Self, IndexError> {
        let mut on = true;
        for letter in letters.chars() {
            if letter == '-' {
                on = false;
                continue;
            }
            let flag = Flag::of(letter).ok_or_else(|| {
                IndexError::illegal_argument(format!(
                    "the regular expression flag [{letter}] is not supported by Edgewit"
                ))
            })?;
            self.set(flag, on);
        }
        Ok(self)
    }
}

/// `pattern`, which starts with `flags`.
///
/// # Errors
///
/// Edgewit's `illegal_argument_exception` for a flag inside the pattern that only Java has.
pub fn translate(pattern: &str, flags: Flags) -> Result<String, IndexError> {
    let mut out = String::with_capacity(pattern.len());
    if flags.has(Flag::Insensitive) {
        out.push_str("(?i)");
    }
    // The flags around each group that is open.
    let mut around = Vec::new();
    let mut flags = flags;
    let mut rest = pattern;
    while let Some(c) = rest.chars().next() {
        let after = &rest[c.len_utf8()..];
        rest = after;
        match c {
            '\\' => rest = escape(after, false, &mut out),
            '[' => rest = class(after, flags, &mut out),
            '(' => {
                around.push(flags);
                out.push('(');
                if let Some((letters, end, after)) = inline(after) {
                    let before = flags;
                    flags = flags.with(letters)?;
                    let changed =
                        match (before.has(Flag::Insensitive), flags.has(Flag::Insensitive)) {
                            (false, true) => "i",
                            (true, false) => "-i",
                            _ => "",
                        };
                    if end == ')' {
                        around.pop();
                        out.push_str(if changed.is_empty() { "?:" } else { "?" });
                    } else {
                        out.push('?');
                    }
                    out.push_str(changed);
                    out.push(end);
                    rest = after;
                }
            }
            ')' => {
                flags = around.pop().unwrap_or(flags);
                out.push(')');
            }
            '.' | '^' | '$' => out.push_str(line(c, flags)),
            '#' if flags.has(Flag::Comments) => {
                rest = after.find(line_ends(flags)).map_or("", |end| &after[end..]);
            }
            _ if flags.has(Flag::Comments) && is_space(c) => {}
            _ if flags.has(Flag::Insensitive) && !flags.has(Flag::UnicodeCase) && !c.is_ascii() => {
                let _ = write!(out, "(?-i:{c})");
            }
            _ => out.push(c),
        }
    }
    Ok(out)
}

/// The flags of `(?im)` and `(?im:`, what ends them, and what follows, for the text after the `(`.
fn inline(text: &str) -> Option<(&str, char, &str)> {
    let text = text.strip_prefix('?')?;
    let end = text.find(|c: char| !c.is_ascii_alphabetic() && c != '-')?;
    let close = text[end..].chars().next()?;
    matches!(close, ')' | ':').then(|| (&text[..end], close, &text[end + 1..]))
}

/// What `.`, `^` and `$` are. Java does not split `\r\n`, and has no line after the last line end.
fn line(c: char, flags: Flags) -> &'static str {
    match (c, flags.has(Flag::Unix)) {
        ('.', _) if flags.has(Flag::All) => "(?s:.)",
        ('.', true) => "[^\\n]",
        ('.', false) => "[^\\n\\r\\x{85}\\x{2028}\\x{2029}]",
        ('^', _) if !flags.has(Flag::Lines) => "\\A",
        ('^', true) => "(?:(?!\\z)(?:\\A|(?<=\\n)))",
        ('^', false) => "(?:(?!\\z)(?:\\A|(?<=[\\n\\x{85}\\x{2028}\\x{2029}])|(?<=\\r)(?!\\n)))",
        (_, true) if flags.has(Flag::Lines) => "(?=\\n|\\z)",
        (_, false) if flags.has(Flag::Lines) => {
            "(?=\\r\\n|(?<!\\r)\\n|[\\r\\x{85}\\x{2028}\\x{2029}]|\\z)"
        }
        (_, true) => "(?=\\n?\\z)",
        (_, false) => LAST_LINE_END,
    }
}

/// `$` and `\Z`: the end, or before the line end there.
pub const LAST_LINE_END: &str = "(?=(?:\\r\\n|(?<!\\r)\\n|[\\r\\x{85}\\x{2028}\\x{2029}])?\\z)";

fn line_ends(flags: Flags) -> &'static [char] {
    if flags.has(Flag::Unix) {
        &['\n']
    } else {
        &['\n', '\r', '\u{85}', '\u{2028}', '\u{2029}']
    }
}

/// What `COMMENTS` leaves out.
fn is_space(c: char) -> bool {
    matches!(c, '\t'..='\r' | ' ')
}

/// Writes the class that `rest` goes on with after its `[`, and gives what follows it. `--`, `~~` and `[:` are
/// operators in `fancy-regex` alone.
fn class<'a>(rest: &'a str, flags: Flags, out: &mut String) -> &'a str {
    out.push('[');
    let mut rest = rest;
    if let Some(after) = rest.strip_prefix('^') {
        out.push('^');
        rest = after;
    }
    let mut before = '[';
    while let Some(c) = rest.chars().next() {
        rest = &rest[c.len_utf8()..];
        match c {
            '\\' => rest = escape(rest, true, out),
            '[' => rest = class(rest, flags, out),
            ']' if before != '[' => {
                out.push(']');
                return rest;
            }
            ']' | ':' => out.extend(['\\', c]),
            '-' | '~' if before == c => out.extend(['\\', c]),
            _ if flags.has(Flag::Comments) && is_space(c) => continue,
            _ => out.push(c),
        }
        before = if c == '[' { ']' } else { c };
    }
    rest
}

/// Writes the escape that `rest` goes on with after a backslash, and gives what follows it.
fn escape<'a>(rest: &'a str, in_class: bool, out: &mut String) -> &'a str {
    let Some(c) = rest.chars().next() else {
        out.push('\\');
        return rest;
    };
    let after = &rest[c.len_utf8()..];
    let mut class = |negated: bool, members: &str| {
        if in_class && !negated {
            out.push_str(members);
        } else {
            out.push_str(if negated { "[^" } else { "[" });
            out.push_str(members);
            out.push(']');
        }
    };
    if c == 'Q' {
        let (literal, after) = after.split_once("\\E").unwrap_or((after, ""));
        out.push_str(&fancy_regex::escape(literal));
        return after;
    }
    if let Some((_, members)) = CLASSES
        .iter()
        .find(|(escape, _)| *escape == c.to_ascii_lowercase())
    {
        class(c.is_ascii_uppercase(), members);
        return after;
    }
    if c.eq_ignore_ascii_case(&'p')
        && let Some((name, after)) = after
            .strip_prefix('{')
            .and_then(|name| name.split_once('}'))
    {
        if let Some((_, members)) = POSIX.iter().find(|(posix, _)| *posix == name) {
            class(c == 'P', members);
        } else {
            // `\p{IsLatin}` and `\p{IsAlphabetic}` are `\p{Latin}` and `\p{Alphabetic}`.
            let name = name.strip_prefix("Is").unwrap_or(name);
            out.extend(["\\", c.encode_utf8(&mut [0; 4]), "{", name, "}"]);
        }
        return after;
    }
    match c {
        'b' if !in_class => out.push_str(WORD_BOUNDARY),
        'B' if !in_class => {
            let _ = write!(out, "(?!{WORD_BOUNDARY})");
        }
        'Z' if !in_class => out.push_str(LAST_LINE_END),
        _ => out.extend(['\\', c]),
    }
    after
}

/// `\\b`.
pub const WORD_BOUNDARY: &str =
    "(?:(?<=[0-9A-Za-z_])(?![0-9A-Za-z_])|(?<![0-9A-Za-z_])(?=[0-9A-Za-z_]))";
