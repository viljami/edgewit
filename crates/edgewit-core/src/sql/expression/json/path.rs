//! The paths of the JSON functions: `a.b`, `a{}` for every value of a list, `a{0}` for one, and what `JSONPath` has besides:
//! `a[0,2]`, `a[1:3]`, `a['b']`, `*` and `..b`.

use super::doc::Doc;
use crate::sql::expression::eval::Bad;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Name(String),
    /// Every value of a list or an object.
    All,
    /// A place in a list, a negative one from the end.
    At(i64),
    Among(Vec<i64>),
    Range(Option<i64>, Option<i64>),
    /// What follows, at any depth.
    Below,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Path(pub Vec<Step>);

impl Path {
    /// The path that `text` writes, with or without `$.` before it; `None` for one that is not to be read.
    pub fn read(text: &str) -> Result<Option<Self>, Bad> {
        let bare = text.strip_prefix('$').unwrap_or(text);
        let mut rest = if text.starts_with("$.") {
            &bare[1..]
        } else {
            bare
        };
        let mut steps = Vec::new();
        // Whether a name may stand here: at the start, and after a dot.
        let mut is_open = true;
        while let Some(first) = rest.chars().next() {
            let (step, after) = match first {
                '{' => {
                    let Some((inner, after)) = rest[1..].split_once('}') else {
                        return Err(Bad::illegal(
                            "Unmatched { in input when converting json path",
                        ));
                    };
                    let inner = inner.trim();
                    (
                        if inner.is_empty() {
                            Some(Step::All)
                        } else {
                            place(inner)
                        },
                        after,
                    )
                }
                '[' => match rest[1..].split_once(']') {
                    Some((inner, after)) => (place(inner.trim()), after),
                    None => return Ok(None),
                },
                '.' => {
                    rest = &rest[1..];
                    if rest.is_empty() {
                        return Ok(None);
                    }
                    let is_deep = is_open || rest.starts_with('.');
                    if !is_open {
                        rest = rest.strip_prefix('.').unwrap_or(rest);
                    }
                    if is_deep {
                        if rest.is_empty()
                            || rest.starts_with('.')
                            || steps.last() == Some(&Step::Below)
                        {
                            return Ok(None);
                        }
                        steps.push(Step::Below);
                    }
                    is_open = true;
                    continue;
                }
                _ if is_open => {
                    let end = rest.find(['.', '{', '[']).unwrap_or(rest.len());
                    (name(&rest[..end]), &rest[end..])
                }
                _ => return Ok(None),
            };
            let Some(step) = step else {
                return Ok(None);
            };
            steps.push(step);
            rest = after;
            is_open = false;
        }
        Ok(Some(Self(steps)))
    }

    /// Whether the path leads to one value at most.
    fn is_single(&self) -> bool {
        let is_single = |step: &Step| matches!(step, Step::Name(_) | Step::At(_));
        self.0.iter().all(is_single)
    }

    /// The value the path leads to in `doc`, or a list of all where it may lead to several.
    pub fn find(&self, doc: &Doc) -> Option<Doc> {
        if self.is_single() {
            let mut at = doc;
            for step in &self.0 {
                at = step.children(at).next()?;
            }
            return Some(at.clone());
        }
        let sure = self
            .0
            .iter()
            .take_while(|step| matches!(step, Step::Name(_)));
        let mut at = doc;
        for step in sure {
            at = step.children(at).next()?;
        }
        let mut found = Vec::new();
        collect(doc, &self.0, &mut found);
        Some(Doc::List(found))
    }
}

/// Adds the values of `doc` that `steps` lead to.
fn collect(doc: &Doc, steps: &[Step], found: &mut Vec<Doc>) {
    match steps.split_first() {
        None => found.push(doc.clone()),
        Some((Step::Below, rest)) => {
            collect(doc, rest, found);
            for child in Step::All.children(doc) {
                collect(child, steps, found);
            }
        }
        Some((step, rest)) => {
            for child in step.children(doc) {
                collect(child, rest, found);
            }
        }
    }
}

impl Step {
    /// The values right in `doc` that the step leads to.
    fn children<'a>(&self, doc: &'a Doc) -> Box<dyn Iterator<Item = &'a Doc> + 'a> {
        match doc {
            Doc::List(items) => {
                let places = self.places(items.len());
                Box::new(places.into_iter().filter_map(|at| items.get(at)))
            }
            Doc::Map(fields) => match self {
                Self::All => Box::new(fields.iter().map(|(_, value)| value)),
                Self::Name(name) => {
                    let found = fields.iter().find(|(known, _)| known == name);
                    Box::new(found.map(|(_, value)| value).into_iter())
                }
                _ => Box::new(std::iter::empty()),
            },
            _ => Box::new(std::iter::empty()),
        }
    }

    /// The places that the step names in a list of `length` values.
    pub fn places(&self, length: usize) -> Vec<usize> {
        let place = |at: i64| from_end(length, at);
        let within = |at: &usize| *at < length;
        match self {
            Self::All => (0..length).collect(),
            Self::At(at) => place(*at).filter(within).into_iter().collect(),
            Self::Among(all) => all
                .iter()
                .filter_map(|at| place(*at))
                .filter(within)
                .collect(),
            Self::Range(from, to) => {
                let from = from.map_or(0, |at| place(at).unwrap_or(0));
                let to = to.map_or(length, |at| place(at).unwrap_or(0)).min(length);
                (from..to).collect()
            }
            Self::Name(_) | Self::Below => Vec::new(),
        }
    }
}

/// The place `at` in a list of `length` values, `None` for one before its start.
fn from_end(length: usize, at: i64) -> Option<usize> {
    match usize::try_from(at) {
        Ok(at) => Some(at),
        Err(_) => length.checked_sub(usize::try_from(at.unsigned_abs()).ok()?),
    }
}

/// The step to a name, `None` for one that `JSONPath` reads only in quotes or as a function.
fn name(name: &str) -> Option<Step> {
    if name.contains([' ', '(', '?', '@', '$']) {
        return None;
    }
    Some(if name == "*" {
        Step::All
    } else {
        Step::Name(name.to_owned())
    })
}

/// The step that brackets hold.
fn place(inner: &str) -> Option<Step> {
    if inner == "*" {
        return Some(Step::All);
    }
    let quoted = |mark: char| inner.strip_prefix(mark)?.strip_suffix(mark);
    if let Some(name) = quoted('\'').or_else(|| quoted('"')) {
        return Some(Step::Name(name.to_owned()));
    }
    let number = |text: &str| text.trim().parse::<i64>().ok();
    if let Some((from, to)) = inner.split_once(':') {
        let end = |text: &str| {
            if text.trim().is_empty() {
                Some(None)
            } else {
                number(text).map(Some)
            }
        };
        return Some(Step::Range(end(from)?, end(to)?));
    }
    if inner.contains(',') {
        return inner
            .split(',')
            .map(number)
            .collect::<Option<_>>()
            .map(Step::Among);
    }
    number(inner).map(Step::At)
}

#[cfg(test)]
mod tests;
