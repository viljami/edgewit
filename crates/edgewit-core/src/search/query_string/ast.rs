//! What a query string parses into ([`super::syntax`]).

/// How a clause takes part in its group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Occur {
    Must,
    Should,
    MustNot,
    /// The only clause of its group, written without an operator: the group is that clause, and no `bool` that
    /// `minimum_should_match` counts the clauses of.
    Alone,
}

/// One clause of the parsed query.
#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    /// A term, analyzed by its field; `text` is unescaped.
    Term {
        field: Option<String>,
        text: String,
        boost: Option<f32>,
    },
    /// Two or more neighbouring terms of the group's field: one text for each field, unescaped.
    Words { words: Vec<String> },
    Phrase {
        field: Option<String>,
        text: String,
        slop: u32,
        boost: Option<f32>,
    },
    /// A term with an unescaped `*` or `?`; `pattern` keeps `\` escapes, as wildcard queries read them.
    Pattern {
        field: Option<String>,
        pattern: String,
        boost: Option<f32>,
    },
    /// `/regex/`: a Lucene regular expression, `\/` escapes kept.
    Regex {
        field: Option<String>,
        pattern: String,
        boost: Option<f32>,
    },
    /// `term~` or `term~N`: a fuzzy term, `similarity` the `N` if any.
    Fuzzy {
        field: Option<String>,
        text: String,
        similarity: Option<f32>,
        boost: Option<f32>,
    },
    Range {
        field: Option<String>,
        lower: Option<String>,
        upper: Option<String>,
        include_lower: bool,
        include_upper: bool,
        boost: Option<f32>,
    },
    /// `*`: the documents that have the field, or every one if the field is `*`.
    Exists {
        field: Option<String>,
        boost: Option<f32>,
    },
    Group {
        field: Option<String>,
        clauses: Vec<(Occur, Node)>,
        boost: Option<f32>,
    },
}

/// Whether the analyzer leaves no words of a clause on its field, or on the default ones. Lucene's parsers go on as if such a
/// clause were not there: `fox AND the` is `fox` on an `english` field.
pub type IsGone<'a> = &'a dyn Fn(Option<&str>, &Node) -> bool;

/// Whether bare clauses are `OR`ed or `AND`ed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Operator {
    #[default]
    Or,
    And,
}

/// Every document.
#[must_use]
pub fn everything() -> Node {
    Node::Exists {
        field: Some("*".to_owned()),
        boost: None,
    }
}

/// A word as a term, a pattern or a lone `*`.
pub(super) fn term(field: Option<String>, raw: &str) -> Node {
    if raw == "*" {
        return Node::Exists { field, boost: None };
    }
    let mut escaped = false;
    let wild = raw.chars().any(|c| {
        let special = !escaped && (c == '*' || c == '?');
        escaped = !escaped && c == '\\';
        special
    });
    if wild {
        Node::Pattern {
            field,
            pattern: raw.to_owned(),
            boost: None,
        }
    } else {
        Node::Term {
            field,
            text: unescape(raw),
            boost: None,
        }
    }
}

/// A term made fuzzy by `~`; Lucene reads and ignores the `~` of anything else, such as a pattern.
pub(super) fn fuzzy(node: Node, similarity: Option<f32>) -> Node {
    match node {
        Node::Term { field, text, boost } => Node::Fuzzy {
            field,
            text,
            similarity,
            boost,
        },
        other => other,
    }
}

pub(super) fn with_boost(node: Node, value: f32) -> Node {
    match node {
        Node::Term { field, text, .. } => Node::Term {
            field,
            text,
            boost: Some(value),
        },
        Node::Phrase {
            field, text, slop, ..
        } => Node::Phrase {
            field,
            text,
            slop,
            boost: Some(value),
        },
        Node::Exists { field, .. } => Node::Exists {
            field,
            boost: Some(value),
        },
        Node::Pattern { field, pattern, .. } => Node::Pattern {
            field,
            pattern,
            boost: Some(value),
        },
        Node::Regex { field, pattern, .. } => Node::Regex {
            field,
            pattern,
            boost: Some(value),
        },
        Node::Fuzzy {
            field,
            text,
            similarity,
            ..
        } => Node::Fuzzy {
            field,
            text,
            similarity,
            boost: Some(value),
        },
        Node::Range {
            field,
            lower,
            upper,
            include_lower,
            include_upper,
            ..
        } => Node::Range {
            field,
            lower,
            upper,
            include_lower,
            include_upper,
            boost: Some(value),
        },
        Node::Group { field, clauses, .. } => Node::Group {
            field,
            clauses,
            boost: Some(value),
        },
        Node::Words { .. } => node,
    }
}

/// `text` without its `\` escapes.
#[must_use]
pub fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(next) = chars.next() {
                out.push(next);
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// The clauses of the widest group in `clauses`, itself included; each of neighbouring words is a clause.
#[must_use]
pub fn widest(clauses: &[(Occur, Node)]) -> usize {
    clauses
        .iter()
        .map(|(_, node)| match node {
            Node::Group { clauses, .. } => widest(clauses),
            _ => 0,
        })
        .fold(
            clauses.iter().map(|(_, node)| width(node)).sum(),
            usize::max,
        )
}

/// How many clauses of its group `node` is.
fn width(node: &Node) -> usize {
    match node {
        Node::Words { words } => words.len(),
        _ => 1,
    }
}

/// The regular expressions in `clauses` and their groups.
#[must_use]
pub fn regexes(clauses: &[(Occur, Node)]) -> Vec<&str> {
    clauses
        .iter()
        .flat_map(|(_, node)| match node {
            Node::Regex { pattern, .. } => vec![pattern.as_str()],
            Node::Group { clauses, .. } => regexes(clauses),
            _ => Vec::new(),
        })
        .collect()
}
