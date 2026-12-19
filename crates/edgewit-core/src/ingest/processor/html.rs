//! `html_strip`: removes HTML from a string field as Lucene's `HTMLStripCharFilter` does: inline elements (`b`,
//! `span`, `a`, ...) vanish, every other element becomes a line break, `script` and `style` go with their content,
//! comments and declarations vanish, `CDATA` keeps its text, and character references are decoded (`&nbsp;` to a
//! space). A text without both `<` and `>` is left as it is, as OpenSearch does.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/html-strip/>

mod entities;

use super::{Step, case::Strings};
use crate::{error::IndexError, ingest::config::Config};

/// Elements Lucene removes without a line break.
const INLINE: [&str; 31] = [
    "a", "abbr", "acronym", "b", "basefont", "bdo", "big", "cite", "code", "dfn", "em", "font",
    "i", "img", "input", "kbd", "label", "q", "s", "samp", "select", "small", "span", "strike",
    "strong", "sub", "sup", "textarea", "tt", "u", "var",
];

/// References Lucene also reads in upper case.
const UPPER_CASE: [&str; 6] = ["AMP", "COPY", "GT", "LT", "QUOT", "REG"];

/// Parses `html_strip`: `field`, `target_field`, `ignore_missing`.
///
/// # Errors
///
/// OpenSearch's `parse_exception` for missing options.
pub fn parse(config: &mut Config) -> Result<Box<dyn Step>, IndexError> {
    Ok(Box::new(Strings::parse(
        config,
        Box::new(|text: &str| Ok(strip(text))),
    )?))
}

/// `text` without its HTML.
#[must_use]
pub fn strip(text: &str) -> String {
    if !text.contains('<') || !text.contains('>') {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while at < chars.len() {
        match chars[at] {
            '&' => {
                if let Some((decoded, end)) = reference(&chars, at) {
                    out.push(decoded);
                    at = end;
                } else {
                    out.push('&');
                    at += 1;
                }
            }
            '<' if starts_with(&chars, at, "<![CDATA[") => {
                // CDATA keeps its text; an unclosed one runs to the end of the text.
                let end = find(&chars, at + 9, "]]>").unwrap_or(chars.len());
                out.extend(&chars[at + 9..end]);
                at = (end + 3).min(chars.len());
            }
            '<' => {
                if let Some((replacement, end)) = markup(&chars, at) {
                    out.push_str(replacement);
                    at = end;
                } else {
                    out.push('<');
                    at += 1;
                }
            }
            ch => {
                out.push(ch);
                at += 1;
            }
        }
    }
    out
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

/// What the markup at `at` (a `<`) becomes, and where it ends; `None` when it is not markup.
fn markup(chars: &[char], at: usize) -> Option<(&'static str, usize)> {
    if starts_with(chars, at, "<!--") {
        // An unclosed comment runs to the end of the text.
        let end = find(chars, at + 4, "-->").map_or(chars.len(), |end| end + 3);
        return Some(("", end));
    }
    if starts_with(chars, at, "<!") || starts_with(chars, at, "<?") {
        let end = (at + 2..chars.len()).find(|&end| chars[end] == '>')?;
        return Some(("", end + 1));
    }
    let (name, closing, end) = tag(chars, at)?;
    if !closing && (name == "script" || name == "style") {
        // An unclosed one takes the rest of the text with it.
        let close = find(chars, end, &format!("</{name}"));
        let after = close.and_then(|close| (close..chars.len()).find(|&gt| chars[gt] == '>'));
        return Some(after.map_or(("", chars.len()), |gt| ("\n", gt + 1)));
    }
    Some((
        if INLINE.contains(&name.as_str()) {
            ""
        } else {
            "\n"
        },
        end,
    ))
}

/// The lower-case name of the tag at `at`, whether it closes, and where it ends; `None` when it is not a tag.
fn tag(chars: &[char], at: usize) -> Option<(String, bool, usize)> {
    let mut index = at + 1;
    let closing = chars.get(index) == Some(&'/');
    if closing {
        index += 1;
    } else {
        while chars.get(index).is_some_and(|ch| ch.is_whitespace()) {
            index += 1;
        }
    }
    let first = *chars.get(index)?;
    if !(first.is_ascii_alphabetic() || first == '_' || first == ':') {
        return None;
    }
    let start = index;
    while chars
        .get(index)
        .is_some_and(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '.' | '_' | ':'))
    {
        index += 1;
    }
    let name: String = chars[start..index]
        .iter()
        .collect::<String>()
        .to_ascii_lowercase();
    let mut quote = None;
    while let Some(&ch) = chars.get(index) {
        match (quote, ch) {
            (Some(open), ch) if ch == open => quote = None,
            (None, '"' | '\'') => quote = Some(ch),
            (None, '>') => return Some((name, closing, index + 1)),
            (None, '<') => return None,
            _ => {}
        }
        index += 1;
    }
    None
}

/// The character a reference at `at` (a `&`) stands for, and where it ends.
fn reference(chars: &[char], at: usize) -> Option<(char, usize)> {
    let semicolon = (at + 1..chars.len().min(at + 34)).find(|&end| chars[end] == ';')?;
    let body: String = chars[at + 1..semicolon].iter().collect();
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
    Some((char::from_u32(code).unwrap_or('\u{FFFD}'), semicolon + 1))
}

#[cfg(test)]
mod tests;
