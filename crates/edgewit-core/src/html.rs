//! HTML taken out of a text as Lucene's `HTMLStripCharFilter` does it: inline elements (`b`, `span`, `a`, ...) vanish, every
//! other element becomes a line break, `script` and `style` go with their content, comments and declarations vanish,
//! `CDATA` keeps its text, and character references are decoded (`&nbsp;` to a space).

mod entities;

use crate::analysis::offsets::Edit;

/// Elements Lucene removes without a line break.
const INLINE: [&str; 31] = [
    "a", "abbr", "acronym", "b", "basefont", "bdo", "big", "cite", "code", "dfn", "em", "font",
    "i", "img", "input", "kbd", "label", "q", "s", "samp", "select", "small", "span", "strike",
    "strong", "sub", "sup", "textarea", "tt", "u", "var",
];

/// References Lucene also reads in upper case.
const UPPER_CASE: [&str; 6] = ["AMP", "COPY", "GT", "LT", "QUOT", "REG"];

/// What replaces the HTML in `text`. The elements named in `kept` stay.
#[must_use]
pub fn edits(text: &str, kept: &[String]) -> Vec<Edit> {
    let chars: Vec<char> = text.chars().collect();
    let mut bytes: Vec<usize> = text.char_indices().map(|(at, _)| at).collect();
    bytes.push(text.len());
    let mut edits = Vec::new();
    let mut at = 0;
    let mut replace = |from: usize, to: usize, with: String| {
        edits.push(Edit {
            start: bytes[from],
            end: bytes[to],
            with,
        });
    };
    let mut close = None;
    // The next `>` from an index on, looked for once: a text may have many `<!` and none.
    let mut closes = |from: usize| {
        if close.is_none_or(|close| close < from) {
            close = Some(
                (from..chars.len())
                    .find(|&at| chars[at] == '>')
                    .unwrap_or(usize::MAX),
            );
        }
        close.filter(|close| *close < usize::MAX)
    };
    while at < chars.len() {
        let end = match chars[at] {
            '&' => reference(&chars, at).map(|(decoded, end)| {
                replace(at, end, decoded.to_string());
                end
            }),
            '<' if starts_with(&chars, at, "<![CDATA[") => {
                // CDATA keeps its text; an unclosed one runs to the end of the text.
                let close = find(&chars, at + 9, "]]>").unwrap_or(chars.len());
                let end = (close + 3).min(chars.len());
                replace(at, at + 9, String::new());
                if close < end {
                    replace(close, end, String::new());
                }
                Some(end)
            }
            '<' => markup(&chars, at, &mut closes).map(|(replacement, end)| {
                let stays = tag(&chars, at).is_some_and(|tag| {
                    kept.iter().any(|kept| kept.eq_ignore_ascii_case(&tag.name))
                });
                if !stays {
                    replace(at, end, replacement.to_owned());
                }
                end
            }),
            _ => None,
        };
        at = end.unwrap_or(at + 1);
    }
    edits
}

fn starts_with(chars: &[char], at: usize, prefix: &str) -> bool {
    prefix.chars().enumerate().all(|(offset, expected)| {
        chars
            .get(at + offset)
            .is_some_and(|ch| ch.eq_ignore_ascii_case(&expected))
    })
}

fn find(chars: &[char], from: usize, needle: &str) -> Option<usize> {
    (from..chars.len()).find(|&at| starts_with(chars, at, needle))
}

/// What the markup at `at` (a `<`) becomes, and where it ends; `None` when it is not markup. `closes` finds the next
/// `>`.
fn markup(
    chars: &[char],
    at: usize,
    closes: &mut impl FnMut(usize) -> Option<usize>,
) -> Option<(&'static str, usize)> {
    if starts_with(chars, at, "<!--") {
        // An unclosed comment runs to the end of the text.
        let end = find(chars, at + 4, "-->").map_or(chars.len(), |end| end + 3);
        return Some(("", end));
    }
    if starts_with(chars, at, "<!") {
        return Some(("", closes(at + 2)? + 1));
    }
    if starts_with(chars, at, "<?") {
        let end = closes(at + 3).filter(|end| chars[end - 1] == '?')?;
        return Some(("", end + 1));
    }
    let tag = tag(chars, at)?;
    if tag.end == chars.len() && chars[tag.end - 1] != '>' {
        return Some(("", tag.end));
    }
    if !tag.closing && (tag.name == "script" || tag.name == "style") {
        // An unclosed one takes the rest of the text with it.
        let after = after_script(chars, tag.end, &tag.name);
        return Some(after.map_or(("", chars.len()), |after| ("\n", after)));
    }
    let inline = INLINE.contains(&tag.name.as_str());
    Some((if inline { "" } else { "\n" }, tag.end))
}

/// Where the element `name`, whose content starts at `at`, ends. An end tag in a comment does not count.
fn after_script(chars: &[char], at: usize, name: &str) -> Option<usize> {
    let mut at = at;
    while at < chars.len() {
        if starts_with(chars, at, "<!--") {
            at = find(chars, at + 4, "-->")? + 3;
            continue;
        }
        if starts_with(chars, at, "</") {
            let start = skip_spaces(chars, at + 2);
            let end = skip_spaces(chars, start + name.len());
            if starts_with(chars, start, name) && chars.get(end) == Some(&'>') {
                return Some(end + 1);
            }
        }
        at += 1;
    }
    None
}

fn skip_spaces(chars: &[char], from: usize) -> usize {
    (from..chars.len())
        .find(|&at| !chars[at].is_whitespace())
        .unwrap_or(chars.len())
}

struct Tag {
    /// In lower case.
    name: String,
    closing: bool,
    end: usize,
}

/// The tag at `at`; `None` when there is none. The text may end right after its name.
fn tag(chars: &[char], at: usize) -> Option<Tag> {
    let closing = chars.get(at + 1) == Some(&'/');
    let start = skip_spaces(chars, at + 1 + usize::from(closing));
    let first = *chars.get(start)?;
    if !(first.is_alphabetic() || first == '_' || first == ':') {
        return None;
    }
    let after = (start..chars.len())
        .find(|&at| !(chars[at].is_alphanumeric() || matches!(chars[at], '-' | '.' | '_' | ':')))
        .unwrap_or(chars.len());
    let name = chars[start..after]
        .iter()
        .collect::<String>()
        .to_ascii_lowercase();
    let end = if after == chars.len() {
        after
    } else {
        tag_end(chars, after)?
    };
    Some(Tag { name, closing, end })
}

/// Where the tag ends whose name ends at `from`. A `>` in a quoted value does not end it.
fn tag_end(chars: &[char], from: usize) -> Option<usize> {
    let mut at = from;
    // Whether a value would start here.
    let mut value = false;
    while let Some(&c) = chars.get(at) {
        match c {
            '>' => return Some(at + 1),
            '<' => return None,
            '"' | '\'' if value => {
                if let Some(close) = (at + 1..chars.len()).find(|&close| chars[close] == c) {
                    at = close;
                }
                value = false;
            }
            _ => value = c == '=' || value && c.is_whitespace(),
        }
        at += 1;
    }
    None
}

/// The character a reference at `at` (a `&`) stands for, and where it ends: after its `;`, or with the text.
fn reference(chars: &[char], at: usize) -> Option<(char, usize)> {
    let end = (at + 1..chars.len().min(at + 34))
        .find(|&end| chars[end] == ';')
        .or_else(|| (chars.len() < at + 34).then_some(chars.len()))?;
    let body: String = chars[at + 1..end].iter().collect();
    let code = if let Some(number) = body.strip_prefix('#') {
        let (digits, radix) = match number.strip_prefix(['x', 'X']) {
            Some(hex) => (hex, 16),
            None => (number, 10),
        };
        if digits.is_empty() || !digits.chars().all(|ch| ch.is_digit(radix)) {
            return None;
        }
        u32::from_str_radix(digits, radix)
            .ok()
            .filter(|code| *code <= 0x10_FFFF)?
    } else {
        let name = if UPPER_CASE.contains(&body.as_str()) {
            body.to_ascii_lowercase()
        } else {
            body
        };
        let found = entities::ENTITIES.binary_search_by(|(entity, _)| (*entity).cmp(name.as_str()));
        let code = entities::ENTITIES[found.ok()?].1;
        if code == 0xA0 { u32::from(' ') } else { code }
    };
    Some((
        char::from_u32(code).unwrap_or('\u{FFFD}'),
        (end + 1).min(chars.len()),
    ))
}
