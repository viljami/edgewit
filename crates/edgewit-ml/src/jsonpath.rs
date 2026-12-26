//! The JSON paths that pick a part of a model's answer: `$`, `.name`, `['name']`, `[0]`, `[-1]`, `[*]`, `.*` and
//! `..name`.

use serde_json::Value;

use crate::Refusal;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Step {
    Name(String),
    At(i64),
    All,
    /// Every value of this name, at any depth.
    Deep(String),
}

/// A path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Path(Vec<Step>);

impl Path {
    /// The path that `text` writes.
    ///
    /// # Errors
    ///
    /// It has a part that is not supported here, such as a filter.
    pub fn parse(text: &str) -> Result<Self, Refusal> {
        let wrong = || Refusal::bad(format!("[{text}] is not a JSON path that Edgewit reads"));
        let mut rest = text.trim();
        rest = rest.strip_prefix('$').unwrap_or(rest);
        if !rest.is_empty() && !rest.starts_with(['.', '[']) {
            return Self::parse(&format!("$.{rest}"));
        }
        let mut steps = Vec::new();
        while !rest.is_empty() {
            let (step, after) = step(rest).ok_or_else(wrong)?;
            steps.push(step);
            rest = after;
        }
        Ok(Self(steps))
    }

    /// What the path picks from `value`: one value, or a list of them when it can lead to several. `None` when it leads
    /// nowhere.
    #[must_use]
    pub fn read(&self, value: &Value) -> Option<Value> {
        let mut found = vec![value];
        for step in &self.0 {
            found = found
                .into_iter()
                .flat_map(|value| next(step, value))
                .collect();
        }
        let is_many = |step: &Step| matches!(step, Step::All | Step::Deep(_));
        if self.0.iter().any(is_many) {
            return Some(found.into_iter().cloned().collect());
        }
        found.first().copied().cloned()
    }
}

impl std::fmt::Display for Path {
    /// As the errors of OpenSearch write a path: `$['data'][*]['embedding']`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("$")?;
        self.0.iter().try_for_each(|step| match step {
            Step::Name(name) => write!(f, "['{name}']"),
            Step::At(at) => write!(f, "[{at}]"),
            Step::All => f.write_str("[*]"),
            Step::Deep(name) => write!(f, "..['{name}']"),
        })
    }
}

/// The step that `text` begins with, and what follows it.
fn step(text: &str) -> Option<(Step, &str)> {
    if let Some(rest) = text.strip_prefix("..") {
        let (name, rest) = name(rest)?;
        return Some((Step::Deep(name), rest));
    }
    if let Some(rest) = text.strip_prefix('.') {
        if let Some(rest) = rest.strip_prefix('*') {
            return Some((Step::All, rest));
        }
        let (name, rest) = name(rest)?;
        return Some((Step::Name(name), rest));
    }
    let inside = text.strip_prefix('[')?;
    for quote in ['\'', '"'] {
        if let Some(named) = inside.strip_prefix(quote) {
            let (name, rest) = named.split_once(quote)?;
            return Some((Step::Name(name.to_owned()), rest.strip_prefix(']')?));
        }
    }
    let (inside, rest) = inside.split_once(']')?;
    let step = match inside.trim() {
        "*" => Step::All,
        at => Step::At(at.parse().ok()?),
    };
    Some((step, rest))
}

fn name(text: &str) -> Option<(String, &str)> {
    let end = text.find(['.', '[']).unwrap_or(text.len());
    let (name, rest) = text.split_at(end);
    let is_plain = !name.is_empty() && !name.contains(['*', '(', '?', ']']);
    is_plain.then(|| (name.to_owned(), rest))
}

fn next<'a>(step: &Step, value: &'a Value) -> Vec<&'a Value> {
    match (step, value) {
        (Step::Name(name), Value::Object(fields)) => fields.get(name).into_iter().collect(),
        (Step::At(at), Value::Array(values)) => {
            let at = usize::try_from(*at).ok().or_else(|| {
                let back = usize::try_from(at.unsigned_abs()).ok()?;
                values.len().checked_sub(back)
            });
            at.and_then(|at| values.get(at)).into_iter().collect()
        }
        (Step::All, Value::Array(values)) => values.iter().collect(),
        (Step::All, Value::Object(fields)) => fields.values().collect(),
        (Step::Deep(name), value) => {
            let mut found = next(&Step::Name(name.clone()), value);
            for inner in next(&Step::All, value) {
                found.extend(next(step, inner));
            }
            found
        }
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests;
