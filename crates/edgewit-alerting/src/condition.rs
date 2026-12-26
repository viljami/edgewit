//! Conditions that are no scripts: which queries a document has to match, such as `query[name=west] &&
//! !query[tag=test]`, or which monitors have to find something, such as `monitor[id=a] && monitor[id=b]`.

/// How deep parentheses and `!` go.
const DEEPEST: usize = 50;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Condition {
    /// `return true`.
    Any,
    Asks(Part, String),
    Not(Box<Self>),
    /// With `&&` between them.
    All(Vec<Self>),
    /// With `||` between them.
    AnyOf(Vec<Self>),
}

/// What of a query or monitor is named.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Id,
    Name,
    Tag,
}

/// How a part is asked for.
type Token = (&'static str, Part);

const OF_QUERIES: &[Token] = &[
    ("query[id=", Part::Id),
    ("query[name=", Part::Name),
    ("query[tag=", Part::Tag),
];
const OF_MONITORS: &[Token] = &[("monitor[id=", Part::Id)];

impl Condition {
    /// The condition `source` over the queries of a document; `None` when it is something else. Spaces say nothing, as in
    /// OpenSearch.
    #[must_use]
    pub fn of_queries(source: &str) -> Option<Self> {
        if source.trim().trim_end_matches(';') == "return true" {
            return Some(Self::Any);
        }
        Self::parse(source, OF_QUERIES)
    }

    /// The condition `source` over the monitors that found something.
    #[must_use]
    pub fn of_monitors(source: &str) -> Option<Self> {
        Self::parse(source, OF_MONITORS)
    }

    fn parse(source: &str, tokens: &[Token]) -> Option<Self> {
        let source = without_spaces(source);
        let mut rest = source.as_str();
        let condition = either(&mut rest, tokens, DEEPEST)?;
        rest.is_empty().then_some(condition)
    }

    /// Whether it holds where `is_there` says what is, by a part and its text without spaces.
    #[must_use]
    pub fn holds(&self, is_there: &dyn Fn(Part, &str) -> bool) -> bool {
        match self {
            Self::Any => true,
            Self::Asks(part, text) => is_there(*part, text),
            Self::Not(condition) => !condition.holds(is_there),
            Self::All(conditions) => conditions.iter().all(|one| one.holds(is_there)),
            Self::AnyOf(conditions) => conditions.iter().any(|one| one.holds(is_there)),
        }
    }

    /// Whether it asks for `text`.
    #[must_use]
    pub fn names(&self, text: &str) -> bool {
        match self {
            Self::Any => false,
            Self::Asks(_, asked) => asked == text,
            Self::Not(condition) => condition.names(text),
            Self::All(conditions) | Self::AnyOf(conditions) => {
                conditions.iter().any(|one| one.names(text))
            }
        }
    }
}

#[must_use]
pub fn without_spaces(text: &str) -> String {
    text.split_whitespace().collect()
}

/// Conditions with `||` between them, at the start of `rest`.
fn either(rest: &mut &str, tokens: &[Token], depth: usize) -> Option<Condition> {
    let mut conditions = vec![both(rest, tokens, depth)?];
    while take(rest, "||") {
        conditions.push(both(rest, tokens, depth)?);
    }
    Some(Condition::AnyOf(conditions))
}

/// Conditions with `&&` between them.
fn both(rest: &mut &str, tokens: &[Token], depth: usize) -> Option<Condition> {
    let mut conditions = vec![one(rest, tokens, depth)?];
    while take(rest, "&&") {
        conditions.push(one(rest, tokens, depth)?);
    }
    Some(Condition::All(conditions))
}

fn one(rest: &mut &str, tokens: &[Token], depth: usize) -> Option<Condition> {
    let depth = depth.checked_sub(1)?;
    if take(rest, "!") {
        return Some(Condition::Not(Box::new(one(rest, tokens, depth)?)));
    }
    if take(rest, "(") {
        let condition = either(rest, tokens, depth)?;
        return take(rest, ")").then_some(condition);
    }
    let (_, part) = tokens.iter().find(|(start, _)| take(rest, start))?;
    let (value, after) = rest.split_once(']')?;
    *rest = after;
    Some(Condition::Asks(*part, value.to_owned()))
}

/// Whether `rest` starts with `token`, which is then behind it.
fn take(rest: &mut &str, token: &str) -> bool {
    let after = rest.strip_prefix(token);
    *rest = after.unwrap_or(rest);
    after.is_some()
}

#[cfg(test)]
mod tests;
