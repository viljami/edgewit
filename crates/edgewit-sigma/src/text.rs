//! A text with wildcards, as a rule writes it: `*` for any characters, `?` for one, and a backslash before one of these
//! that is meant itself.

/// What OpenSearch's plugin puts a backslash before.
const ESCAPED: &str = "/:\\+-=><!(){}[]^\"~*?";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pattern(Vec<Part>);

#[derive(Debug, Clone, PartialEq, Eq)]
enum Part {
    Text(String),
    /// `*`.
    Any,
    /// `?`.
    One,
}

impl Pattern {
    #[must_use]
    pub fn parse(written: &str) -> Self {
        let mut parts = Vec::new();
        let mut text = String::new();
        let mut rest = written.chars().peekable();
        while let Some(char) = rest.next() {
            let wildcard = match char {
                '\\' => {
                    let escaped = rest.next_if(|next| matches!(next, '*' | '?' | '\\'));
                    text.push(escaped.unwrap_or(char));
                    continue;
                }
                '*' => Part::Any,
                '?' => Part::One,
                _ => {
                    text.push(char);
                    continue;
                }
            };
            if !text.is_empty() {
                parts.push(Part::Text(std::mem::take(&mut text)));
            }
            parts.push(wildcard);
        }
        if !text.is_empty() {
            parts.push(Part::Text(text));
        }
        Self(parts)
    }

    /// One without wildcards.
    #[must_use]
    pub fn plain(text: String) -> Self {
        Self(vec![Part::Text(text)])
    }

    /// The text, when it has no wildcards.
    #[must_use]
    pub fn as_plain(&self) -> Option<&str> {
        match self.0.as_slice() {
            [] => Some(""),
            [Part::Text(text)] => Some(text),
            _ => None,
        }
    }

    /// With any characters before it.
    #[must_use]
    pub fn after_anything(mut self) -> Self {
        if self.0.first() != Some(&Part::Any) {
            self.0.insert(0, Part::Any);
        }
        self
    }

    /// With any characters behind it.
    #[must_use]
    pub fn before_anything(mut self) -> Self {
        if self.0.last() != Some(&Part::Any) {
            self.0.push(Part::Any);
        }
        self
    }

    /// With each of its texts as `change` makes it.
    #[must_use]
    pub fn map(self, change: impl Fn(&str) -> String) -> Self {
        let parts = self.0.into_iter().map(|part| match part {
            Part::Text(text) => Part::Text(change(&text)),
            wildcard => wildcard,
        });
        Self(parts.collect())
    }

    /// Whether the whole of `text` is like it.
    #[must_use]
    pub fn matches(&self, text: &str) -> bool {
        match self.0.as_slice() {
            [] => text.is_empty(),
            [Part::Text(whole)] => text == whole,
            [Part::Any, Part::Text(end)] => text.ends_with(end.as_str()),
            [Part::Text(start), Part::Any] => text.starts_with(start.as_str()),
            [Part::Any, Part::Text(inside), Part::Any] => text.contains(inside.as_str()),
            parts => is_like(parts, text),
        }
    }

    /// As it stands in a query string. A space is `_ws_` there, as in OpenSearch.
    #[must_use]
    pub fn query(&self) -> String {
        let mut query = String::new();
        for part in &self.0 {
            match part {
                Part::Any => query.push('*'),
                Part::One => query.push('?'),
                Part::Text(text) => {
                    for char in text.chars() {
                        if ESCAPED.contains(char) {
                            query.push('\\');
                        }
                        query.push(char);
                    }
                }
            }
        }
        let query = query.replace(' ', "_ws_");
        if self.as_plain().is_some() {
            format!("\"{query}\"")
        } else {
            query
        }
    }
}

/// Whether `text` is like `parts`. A `*` first stands for nothing, and for one more character each time that what is
/// behind it does not fit; only the last one can still change, so this takes no more than the product of both lengths.
fn is_like(parts: &[Part], text: &str) -> bool {
    let (mut at, mut rest) = (0, text);
    let mut last: Option<(usize, &str)> = None;
    loop {
        let after = match parts.get(at) {
            Some(Part::Any) => {
                last = Some((at, rest));
                Some(rest)
            }
            Some(Part::One) => without_first(rest),
            Some(Part::Text(text)) => rest.strip_prefix(text.as_str()),
            None if rest.is_empty() => return true,
            None => None,
        };
        if let Some(after) = after {
            (at, rest) = (at + 1, after);
            continue;
        }
        let Some((star, from)) = last else {
            return false;
        };
        let Some(from) = without_first(from) else {
            return false;
        };
        (at, rest) = (star, from);
    }
}

fn without_first(text: &str) -> Option<&str> {
    let mut chars = text.chars();
    chars.next()?;
    Some(chars.as_str())
}

#[cfg(test)]
mod tests;
