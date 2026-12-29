//! Patterns for actions, index names, user names and hosts, as OpenSearch's `WildcardMatcher` reads them: `*` matches
//! any run of characters, `?` one character, and a pattern between slashes (`/logs-\d+/`) is a regular expression that
//! must match the whole name. Anything else matches only itself. Matching is case-sensitive.

use regex::Regex;

/// One compiled pattern.
#[derive(Debug, Clone)]
pub enum Pattern {
    Exact(String),
    /// `*` and `?` wildcards.
    Wildcard(String),
    Regex(Regex),
}

impl Pattern {
    /// Compiles `text`. A regular expression that does not compile matches nothing, as in OpenSearch.
    #[must_use]
    pub fn new(text: &str) -> Self {
        if text.len() > 2 && text.starts_with('/') && text.ends_with('/') {
            let body = &text[1..text.len() - 1];
            return Regex::new(&format!("^(?:{body})$"))
                .map_or_else(|_| Self::Exact(text.to_owned()), Self::Regex);
        }
        if text.contains(['*', '?']) {
            Self::Wildcard(text.to_owned())
        } else {
            Self::Exact(text.to_owned())
        }
    }

    /// Compiles `text` for names in lower case: like [`Pattern::new`], but case makes no difference.
    #[must_use]
    pub fn without_case(text: &str) -> Self {
        match Self::new(text) {
            // Lower case would change `\S` in a regular expression.
            Self::Regex(regex) => Regex::new(&format!("(?i){regex}"))
                .map_or_else(|_| Self::Exact(text.to_owned()), Self::Regex),
            Self::Exact(_) | Self::Wildcard(_) => Self::new(&text.to_lowercase()),
        }
    }

    /// Whether `name` matches.
    #[must_use]
    pub fn matches(&self, name: &str) -> bool {
        match self {
            Self::Exact(exact) => exact == name,
            Self::Wildcard(pattern) => wildcard(pattern.as_bytes(), name.as_bytes()),
            Self::Regex(regex) => regex.is_match(name),
        }
    }

    /// Whether a name inside `object` may match, or the name `object` itself.
    #[must_use]
    pub fn may_match_in(&self, object: &str) -> bool {
        let inside = format!("{object}.");
        match self {
            Self::Exact(exact) => exact == object || exact.starts_with(&inside),
            Self::Wildcard(pattern) => {
                let start = pattern.split(['*', '?']).next().unwrap_or_default();
                start.starts_with(&inside) || inside.starts_with(start)
            }
            Self::Regex(_) => true,
        }
    }

    /// Whether every name this pattern matches is also matched by `wider`: used when a request names a pattern of
    /// its own, such as a search on `logs-*` that matches no index yet. Exact and wildcard patterns are compared as
    /// text, a `*` or `?` in `self` being matched by the same character in `wider`; a regular expression in `self` is
    /// covered only by a `*` alone.
    #[must_use]
    pub fn is_covered_by(&self, wider: &Self) -> bool {
        match (self, wider) {
            (_, Self::Wildcard(all)) if all == "*" => true,
            (Self::Exact(text) | Self::Wildcard(text), _) => wider.matches(text),
            (Self::Regex(_), _) => false,
        }
    }
}

/// `*` and `?` matching, iterative with one backtrack point.
fn wildcard(pattern: &[u8], name: &[u8]) -> bool {
    let (mut p, mut n) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while n < name.len() {
        if p < pattern.len() && (pattern[p] == b'?' || pattern[p] == name[n]) {
            p += 1;
            n += 1;
        } else if p < pattern.len() && pattern[p] == b'*' {
            star = Some((p, n));
            p += 1;
        } else if let Some((star_p, star_n)) = star {
            p = star_p + 1;
            n = star_n + 1;
            star = Some((star_p, star_n + 1));
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|&byte| byte == b'*')
}

/// A list of patterns: matches what any of them matches.
#[derive(Debug, Clone, Default)]
pub struct Patterns(Vec<Pattern>);

impl Patterns {
    #[must_use]
    pub fn new<'a>(texts: impl IntoIterator<Item = &'a str>) -> Self {
        Self(texts.into_iter().map(Pattern::new).collect())
    }

    #[must_use]
    pub fn matches(&self, name: &str) -> bool {
        self.0.iter().any(|pattern| pattern.matches(name))
    }

    /// Whether some pattern here covers `requested` ([`Pattern::is_covered_by`]).
    #[must_use]
    pub fn covers(&self, requested: &Pattern) -> bool {
        self.0
            .iter()
            .any(|pattern| requested.is_covered_by(pattern))
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[cfg(test)]
mod tests;
