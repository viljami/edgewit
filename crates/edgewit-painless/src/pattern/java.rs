//! Java's patterns in the words of the crate that searches for them: Java's `\d`, `\w`, `\s`, `\b` and `\p{Alpha}` only
//! know the letters of ASCII, unless a flag asks for Unicode's.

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

/// The flags that a pattern starts with, such as `im` for `(?im)a`, and what stands after them.
pub(super) fn inline(source: &str) -> (&str, &str) {
    let flags = source.strip_prefix("(?").and_then(|of| of.split_once(')'));
    flags
        .filter(|(flags, _)| flags.chars().all(|flag| flag.is_ascii_alphabetic()))
        .unwrap_or(("", source))
}

/// `source` as the crate reads it: with Java's `U` flag, with `m`, and with `u` or `U`, for cases of all letters.
pub(super) fn read(source: &str, is_unicode: bool, has_lines: bool, has_cases: bool) -> String {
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
    let mut classes = 0_usize;
    while let Some(letter) = rest.chars().next() {
        rest = &rest[letter.len_utf8()..];
        match letter {
            '\\' => rest = escaped(rest, &mut to, is_unicode, classes > 0),
            '$' if classes == 0 && !has_lines => to.push_str(r"\Z"),
            '[' => {
                classes += 1;
                to.push('[');
            }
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
        'h' => to.push_str(r"[ \t\u{A0}\u{1680}\u{180E}\u{2000}-\u{200A}\u{202F}\u{205F}\u{3000}]"),
        'R' if !in_class => to.push_str(r"(?:\r\n|[\n\x0B\x0C\r\u{85}\u{2028}\u{2029}])"),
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
