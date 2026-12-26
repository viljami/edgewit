//! The JSON paths that pick a part of a model's answer: `$`, `.name`, `['name']`, `[0]`, `[-1]`, `[*]`, `.*` and
//! `..name`. The processors that ask models find with them what they send, and where the answer goes.

use serde_json::{Map, Value};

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
            return Self::parse(&format!("$.{rest}")).map_err(|_| wrong());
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
        self.picked(self.0.iter().fold(vec![value], step_on))
    }

    /// As [`Path::read`], but the last name of the path counts as `null` for an object without it.
    #[must_use]
    pub fn read_or_null(&self, value: &Value) -> Option<Value> {
        let Some((Step::Name(name), before)) = self.0.split_last() else {
            return self.read(value);
        };
        let objects = before.iter().fold(vec![value], step_on).into_iter();
        let objects = objects.filter_map(Value::as_object);
        self.picked(
            objects
                .map(|fields| fields.get(name).unwrap_or(&Value::Null))
                .collect(),
        )
    }

    fn picked(&self, found: Vec<&Value>) -> Option<Value> {
        let is_many = |step: &Step| matches!(step, Step::All | Step::Deep(_));
        if self.0.iter().any(is_many) {
            return Some(found.into_iter().cloned().collect());
        }
        found.first().copied().cloned()
    }

    /// The paths of the values that this one picks from `value`, with a dot between names and places in lists: `a.0.b`.
    /// The last name of the path need not be there. None for `..name`.
    #[must_use]
    pub fn places(&self, value: &Value) -> Vec<String> {
        let mut found = vec![(String::new(), value)];
        for (at, step) in self.0.iter().enumerate() {
            let is_last = at + 1 == self.0.len();
            found = found
                .iter()
                .flat_map(|(path, value)| {
                    let inner = named(step, value, is_last).into_iter();
                    inner.map(move |(name, value)| {
                        let dot = if path.is_empty() { "" } else { "." };
                        (format!("{path}{dot}{name}"), value)
                    })
                })
                .collect();
        }
        found.into_iter().map(|(path, _)| path).collect()
    }

    /// Puts `new` in place of each value that the path picks from `value`.
    pub fn set(&self, value: &mut Value, new: &Value) {
        change(&self.0, value, new);
    }

    /// Makes an object of each name on the path that `value` does not have.
    pub fn make(&self, value: &mut Value) {
        let mut at = value;
        for step in &self.0 {
            let (Step::Name(name), Value::Object(fields)) = (step, at) else {
                return;
            };
            at = fields
                .entry(name.clone())
                .or_insert_with(|| Value::Object(Map::new()));
        }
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

/// Where `at` is in a list of `length`; `None` when it is before the list.
fn place(at: i64, length: usize) -> Option<usize> {
    usize::try_from(at).ok().or_else(|| {
        let back = usize::try_from(at.unsigned_abs()).ok()?;
        length.checked_sub(back)
    })
}

/// What `step` leads to from each of `found`.
fn step_on<'a>(found: Vec<&'a Value>, step: &Step) -> Vec<&'a Value> {
    let found = found.into_iter();
    found.flat_map(|value| next(step, value)).collect()
}

/// What `step` leads to from `value`, with its name or its place; with `or_null` also a name that is not there.
fn named<'a>(step: &Step, value: &'a Value, or_null: bool) -> Vec<(String, &'a Value)> {
    match (step, value) {
        (Step::Name(name), Value::Object(fields)) => {
            let found = fields.get(name).or(or_null.then_some(&Value::Null));
            found
                .map(|value| (name.clone(), value))
                .into_iter()
                .collect()
        }
        (Step::At(at), Value::Array(values)) => {
            let at = place(*at, values.len());
            let found = at.and_then(|at| Some((at.to_string(), values.get(at)?)));
            found.into_iter().collect()
        }
        (Step::All, Value::Array(values)) => {
            let values = values.iter().enumerate();
            values.map(|(at, value)| (at.to_string(), value)).collect()
        }
        (Step::All, Value::Object(fields)) => {
            let fields = fields.iter();
            fields.map(|(name, value)| (name.clone(), value)).collect()
        }
        _ => Vec::new(),
    }
}

fn change(steps: &[Step], value: &mut Value, new: &Value) {
    let Some((step, rest)) = steps.split_first() else {
        *value = new.clone();
        return;
    };
    match (step, value) {
        (Step::Name(name), Value::Object(fields)) => {
            if let Some(value) = fields.get_mut(name) {
                change(rest, value, new);
            }
        }
        (Step::At(at), Value::Array(values)) => {
            let at = place(*at, values.len());
            if let Some(value) = at.and_then(|at| values.get_mut(at)) {
                change(rest, value, new);
            }
        }
        (Step::All, Value::Array(values)) => {
            for value in values {
                change(rest, value, new);
            }
        }
        (Step::All, Value::Object(fields)) => {
            let values = fields.values_mut();
            values.for_each(|value| change(rest, value, new));
        }
        (Step::Deep(name), value) => {
            let inside: &mut dyn Iterator<Item = &mut Value> = match value {
                Value::Array(values) => &mut values.iter_mut(),
                Value::Object(fields) => &mut fields.values_mut(),
                _ => return,
            };
            inside.for_each(|value| change(steps, value, new));
            if let Some(value) = value.get_mut(name) {
                change(rest, value, new);
            }
        }
        _ => {}
    }
}

fn next<'a>(step: &Step, value: &'a Value) -> Vec<&'a Value> {
    match (step, value) {
        (Step::Name(name), Value::Object(fields)) => fields.get(name).into_iter().collect(),
        (Step::At(at), Value::Array(values)) => {
            let at = place(*at, values.len());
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
