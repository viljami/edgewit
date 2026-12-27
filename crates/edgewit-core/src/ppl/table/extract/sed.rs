//! The texts that take the place of others: `rex mode=sed`, with `s/a/b/` and `y/abc/xyz/`, and the pairs of `replace`
//! (ADR 0408).

use super::unread;
use crate::{
    analysis::budget::Budget,
    java_regex::{JavaRegex, Replacement},
    ppl::{illegal, refused},
    sql::SqlError,
};

/// An expression of `sed`.
#[derive(Debug)]
pub enum Sed {
    /// `s/a/b/`: every match, with `i` only the first unless there is a `g`, with a number that one.
    Swap {
        regex: JavaRegex,
        with: Replacement,
        which: Which,
    },
    /// `y/abc/xy/`: each character by the one at its place, or by none.
    Letters(Vec<(char, Option<char>)>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which {
    Every,
    /// Counted from 0.
    Only(usize),
}

impl Sed {
    /// Reads `text`.
    pub fn read(text: &str) -> Result<Self, SqlError> {
        let failed = || {
            refused(
                "RuntimeException",
                format!("Failed to optimize sed expression: {text}"),
            )
        };
        if let Some(rest) = text.strip_prefix("s/") {
            let parts: Vec<&str> = rest.splitn(3, '/').collect();
            let [from, to, flags] = parts[..] else {
                return Err(failed());
            };
            let which = match flags {
                "" => Which::Every,
                flags if flags.chars().all(|flag| matches!(flag, 'g' | 'i')) => {
                    if flags.contains('g') {
                        Which::Every
                    } else {
                        Which::Only(0)
                    }
                }
                number => {
                    let number: usize = number.parse().map_err(|_| failed())?;
                    number.checked_sub(1).map_or(Which::Every, Which::Only)
                }
            };
            if from.is_empty() {
                return Err(failed());
            }
            let ignores_case = if flags.contains('i') {
                "CASE_INSENSITIVE"
            } else {
                ""
            };
            let regex = JavaRegex::new(from, ignores_case).map_err(unread)?;
            let with = regex.replacement(&grouped(to)).map_err(unread)?;
            return Ok(Self::Swap { regex, with, which });
        }
        if let Some(rest) = text.strip_prefix("y/") {
            let parts: Vec<&str> = rest.splitn(3, '/').collect();
            let [from, to, _] = parts[..] else {
                return Err(failed());
            };
            if from.is_empty() {
                return Err(failed());
            }
            let mut to = to.chars();
            return Ok(Self::Letters(
                from.chars().map(|from| (from, to.next())).collect(),
            ));
        }
        Err(refused(
            "RuntimeException",
            format!("Unsupported sed pattern: {text}"),
        ))
    }

    /// `text` as the expression changes it, up to `budget`.
    pub fn apply(&self, text: &str, budget: &mut Budget) -> String {
        match self {
            Self::Swap {
                regex,
                with,
                which: Which::Every,
            } => regex.replace(text, with, true, budget),
            Self::Swap {
                regex,
                with,
                which: Which::Only(at),
            } => {
                let place = regex.captures(text).nth(*at);
                let Some((place, whole)) = place.and_then(|place| {
                    let whole = place.get(0)?.range();
                    Some((place, whole))
                }) else {
                    return text.to_owned();
                };
                let mut out = text[..whole.start].to_owned();
                with.write(&place, &mut out);
                out.push_str(&text[whole.end..]);
                out
            }
            Self::Letters(letters) => text
                .chars()
                .filter_map(|c| match letters.iter().find(|(from, _)| *from == c) {
                    Some((_, to)) => *to,
                    None => Some(c),
                })
                .collect(),
        }
    }
}

/// The replacement `text` of `sed` as Java writes it: `\1` is `$1`.
fn grouped(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' && chars.peek().is_some_and(char::is_ascii_digit) {
            out.push('$');
        } else {
            out.push(c);
        }
    }
    out
}

/// A pair of `replace`: `'a' with 'b'`, or with `*` for any part, `'a*' with '*b'`.
#[derive(Debug)]
pub struct Swap {
    from: String,
    /// For a pattern, its expression.
    pattern: Option<JavaRegex>,
    /// What stands before each `*` of the replacement, and after the last.
    to: Vec<String>,
}

impl Swap {
    pub fn new(from: &str, to: &str) -> Result<Self, SqlError> {
        let parts = starred(from).ok_or_else(|| {
            illegal("Invalid escape sequence: pattern ends with unescaped backslash")
        })?;
        if !from.contains('*') {
            return Ok(Self {
                from: from.to_owned(),
                pattern: None,
                to: vec![to.to_owned()],
            });
        }
        let to = starred(to).ok_or_else(|| {
            illegal("Invalid escape sequence: replacement ends with unescaped backslash")
        })?;
        let (asked, given) = (parts.len() - 1, to.len() - 1);
        if given > 0 && given != asked {
            return Err(illegal(format!(
                "Error in 'replace' command: Wildcard count mismatch - pattern has {asked} wildcard(s), replacement has \
                 {given}. Replacement must have same number of wildcards or none."
            )));
        }
        let parts: Vec<_> = parts.iter().map(|part| fancy_regex::escape(part)).collect();
        let pattern =
            JavaRegex::native(&format!("\\A{}\\z", parts.join("(.*?)"))).map_err(unread)?;
        Ok(Self {
            from: from.to_owned(),
            pattern: Some(pattern),
            to,
        })
    }

    /// `text` with the pair's first text replaced, up to `budget`.
    pub fn apply(&self, text: &str, budget: &mut Budget) -> String {
        let Some(pattern) = &self.pattern else {
            let longest = text
                .matches(&self.from)
                .count()
                .saturating_mul(self.to[0].len());
            return if self.from.is_empty() || !budget.spend(longest) {
                text.to_owned()
            } else {
                text.replace(&self.from, &self.to[0])
            };
        };
        let Some(found) = pattern.captures(text).next() else {
            return text.to_owned();
        };
        let mut out = String::new();
        for (at, part) in self.to.iter().enumerate() {
            if at > 0 {
                out.push_str(found.get(at).map_or("", |star| star.as_str()));
            }
            out.push_str(part);
        }
        out
    }
}

/// `text` cut at each `*`, where `\` takes the next character as it is; `None` where nothing follows one.
fn starred(text: &str) -> Option<Vec<String>> {
    let mut parts = vec![String::new()];
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        let c = match c {
            '*' => {
                parts.push(String::new());
                continue;
            }
            '\\' => chars.next()?,
            other => other,
        };
        parts.last_mut()?.push(c);
    }
    Some(parts)
}

#[cfg(test)]
mod tests;
