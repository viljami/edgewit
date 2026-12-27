//! The lists of index management's jobs: those whose ids contain a text, sorted and in pages.

use std::cmp::Ordering;

use edgewit_core::{
    catalog::glob_matches,
    error::{ErrorKind, IndexError},
};
use serde_json::Value;

use crate::{error::OpenSearchError, params};

/// The parameters of a list.
pub(crate) const PARAMS: [&str; 5] = ["search", "from", "size", "sortField", "sortDirection"];

/// Which jobs a list shows.
pub(crate) struct Wanted<'a> {
    search: &'a str,
    from: usize,
    size: usize,
    /// The path of the field to sort by.
    field: &'a str,
    descending: bool,
}

impl<'a> Wanted<'a> {
    /// Reads [`PARAMS`]. Without a `sortField` the jobs are sorted by `field`.
    pub(crate) fn read(
        query: &'a [(String, String)],
        field: &'a str,
    ) -> Result<Self, OpenSearchError> {
        let number = |name: &str, default: i32| {
            let number = params::int(query, name)?.unwrap_or(default);
            usize::try_from(number).map_err(|_| {
                OpenSearchError::illegal_argument(format!(
                    "[{name}] parameter cannot be negative, found [{number}]"
                ))
            })
        };
        let text = |name: &str, default: &'a str| params::last(query, name).unwrap_or(default);
        let direction = text("sortDirection", "asc").to_uppercase();
        if direction != "ASC" && direction != "DESC" {
            return Err(OpenSearchError::illegal_argument(format!(
                "No enum constant org.opensearch.search.sort.SortOrder.{direction}"
            )));
        }
        Ok(Self {
            search: text("search", ""),
            from: number("from", 0)?,
            size: number("size", 20)?,
            field: text("sortField", field),
            descending: direction == "DESC",
        })
    }

    /// How many of `jobs`, by their ids as they are shown, there are, and the page of them.
    pub(crate) fn of(
        &self,
        mut jobs: Vec<(String, Value)>,
    ) -> Result<(usize, Vec<Value>), OpenSearchError> {
        let pattern = format!("*{}*", self.search.trim());
        jobs.retain(|(id, _)| glob_matches(&pattern, id));
        let field = self.field.strip_suffix(".keyword").unwrap_or(self.field);
        let path = format!("/{}", field.replace('.', "/"));
        if let Some((_, first)) = jobs.first()
            && first.pointer(&path).is_none()
        {
            let why = format!("No mapping found for [{}] in order to sort on", self.field);
            return Err(IndexError::of(ErrorKind::QueryShardException, why).into());
        }
        jobs.sort_by(|(_, one), (_, other)| {
            let order = compare(one.pointer(&path), other.pointer(&path));
            if self.descending {
                order.reverse()
            } else {
                order
            }
        });
        let total = jobs.len();
        let page = jobs.into_iter().skip(self.from).take(self.size);
        let shown = page.map(|(_, mut job)| {
            job.as_object_mut().map(|job| job.remove("_version"));
            job
        });
        Ok((total, shown.collect()))
    }
}

/// The order of two values of a field: numbers by their value, others as text.
fn compare(one: Option<&Value>, other: Option<&Value>) -> Ordering {
    let number = |value: Option<&Value>| value.and_then(Value::as_i64);
    if let (Some(one), Some(other)) = (number(one), number(other)) {
        return one.cmp(&other);
    }
    let text = |value: Option<&Value>| match value {
        Some(Value::String(text)) => text.clone(),
        value => value.map(Value::to_string).unwrap_or_default(),
    };
    text(one).cmp(&text(other))
}

/// The ids among `known` that the comma list `asked` names, and the names in it that are no pattern: as in OpenSearch,
/// a name finds every id that contains it.
pub(crate) fn named<'a>(
    asked: &str,
    known: impl Iterator<Item = &'a String>,
) -> (Vec<&'a String>, Vec<String>) {
    let asked: Vec<&str> = asked.split(',').filter(|name| !name.is_empty()).collect();
    let is_asked = |id: &&String| {
        let mut names = asked.iter();
        names.any(|name| glob_matches(&format!("*{name}*"), id))
    };
    let plain = asked.iter().filter(|name| !name.contains('*'));
    (
        known.filter(is_asked).collect(),
        plain.map(|name| (*name).to_owned()).collect(),
    )
}
