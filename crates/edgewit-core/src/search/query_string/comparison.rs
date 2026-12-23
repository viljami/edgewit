//! `field:>5` and its like: OpenSearch reads them after Lucene has parsed the query, from the text it looks for in a
//! field. So the text ends where a word or a run of words does, and a `>` without a field is a character like others.

use super::ast::Node;

/// The range that `text` stands for when it starts with `>`, `>=`, `<` or `<=` and more follows.
pub fn range(text: &str) -> Option<Node> {
    let greater = text.starts_with('>');
    let bound = text
        .strip_prefix(['>', '<'])
        .filter(|rest| !rest.is_empty())?;
    let (inclusive, bound) = match bound.strip_prefix('=') {
        Some(rest) if !rest.is_empty() => (true, rest),
        _ => (false, bound),
    };
    let bound = Some(bound.to_owned());
    let (lower, upper) = if greater {
        (bound, None)
    } else {
        (None, bound)
    };
    Some(Node::Range {
        field: None,
        include_lower: inclusive || !greater,
        include_upper: inclusive || greater,
        lower,
        upper,
        boost: None,
    })
}

#[cfg(test)]
mod tests;
