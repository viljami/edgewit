//! The parts of a variable's name, such as those of `doc['price'].value`.

/// A part of a name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part {
    /// `.value`, and what the name starts with.
    Member(String),
    /// `.min()`
    Method(String),
    /// `['price']`
    Key(String),
    /// `[1]`
    Index(String),
}

/// `name` with single quotes around its keys.
pub(crate) fn normal(name: &str) -> String {
    let mut normal = String::with_capacity(name.len());
    let mut quote = None;
    let mut chars = name.chars();
    while let Some(c) = chars.next() {
        match (c, quote) {
            ('\\', Some(_)) => match chars.next() {
                Some('"') => normal.push('"'),
                escaped => {
                    normal.push('\\');
                    normal.extend(escaped);
                }
            },
            ('\'', Some('"')) => normal.push_str("\\'"),
            ('\'' | '"', None) => {
                quote = Some(c);
                normal.push('\'');
            }
            (c, Some(end)) if c == end => {
                quote = None;
                normal.push('\'');
            }
            _ => normal.push(c),
        }
    }
    normal
}

/// The parts of `name`, one of [`Expression::variables`](crate::Expression::variables).
#[must_use]
pub fn parts(name: &str) -> Vec<Part> {
    let mut parts = Vec::new();
    let mut rest = name;
    while !rest.is_empty() {
        let (part, after) = part(rest);
        parts.push(part);
        rest = after;
    }
    parts
}

fn part(rest: &str) -> (Part, &str) {
    if let Some(quoted) = rest.strip_prefix("['") {
        let mut key = String::new();
        let mut chars = quoted.chars();
        while let Some(c) = chars.next() {
            match c {
                '\'' => break,
                '\\' => key.extend(chars.next()),
                c => key.push(c),
            }
        }
        // Behind the bracket.
        return (Part::Key(key), chars.as_str().get(1..).unwrap_or_default());
    }
    if let Some(index) = rest.strip_prefix('[') {
        let (index, after) = index.split_once(']').unwrap_or((index, ""));
        return (Part::Index(index.to_owned()), after);
    }
    let member = rest.strip_prefix('.').unwrap_or(rest);
    let end = member.find(['.', '[', '(']).unwrap_or(member.len());
    let (name, after) = member.split_at(end);
    match after.strip_prefix("()") {
        Some(after) => (Part::Method(name.to_owned()), after),
        None => (Part::Member(name.to_owned()), after),
    }
}
