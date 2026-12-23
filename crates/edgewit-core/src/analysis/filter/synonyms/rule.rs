//! The text of one synonym rule: its parts, and whether it is a rule at all.

/// Checks that `text` is one rule, whatever the analyzer that reads it.
///
/// # Errors
///
/// What is wrong, to follow the text.
pub fn check(text: &str) -> Result<(), &'static str> {
    if text.is_empty() {
        return Err("is no synonym rule: it is empty");
    }
    if text.contains(['\n', '\r']) {
        return Err("is more than one synonym rule: give each line an id of its own");
    }
    if text.starts_with('#') {
        return Err("is no synonym rule: a line that starts with [#] is a comment");
    }
    let sides = pieces(text, "=>");
    if sides.len() > 2 {
        return Err("is no synonym rule: it has more than one [=>]");
    }
    let mut words = sides.iter().flat_map(|side| pieces(side, ","));
    if words.any(|word| word.trim().is_empty()) {
        return Err("is no synonym rule: it has nothing between two separators");
    }
    Ok(())
}

/// The parts of `text` between `separator`s that no `\` is before, without the empty ones. A `\` stays.
pub(super) fn split(text: &str, separator: &str) -> Vec<String> {
    let mut parts = pieces(text, separator);
    parts.retain(|part| !part.is_empty());
    parts
}

/// All the parts of `text` between `separator`s that no `\` is before.
fn pieces(text: &str, separator: &str) -> Vec<String> {
    let mut parts = vec![String::new()];
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if let Some(after) = rest.strip_prefix(separator) {
            parts.push(String::new());
            rest = after;
            continue;
        }
        let mut taken = c.len_utf8();
        if c == '\\' {
            taken += rest[taken..].chars().next().map_or(0, char::len_utf8);
        }
        if let Some(part) = parts.last_mut() {
            part.push_str(&rest[..taken]);
        }
        rest = &rest[taken..];
    }
    parts
}

/// `text` without the `\` before a character.
pub(super) fn unescape(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match (c, chars.clone().next()) {
            ('\\', Some(next)) => {
                out.push(next);
                chars.next();
            }
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests;
