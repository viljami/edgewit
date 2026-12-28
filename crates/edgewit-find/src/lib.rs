//! Searches over a few documents that are held in memory (ADR 0340), such as monitors, connectors and models.
//! OpenSearch keeps them in indices of its own and lets its search look through them; here [`Finder`] reads the queries
//! that its clients send for them.

pub mod table;

use std::cmp::Ordering;

use serde_json::{Map, Value, json};

type Fields = Map<String, Value>;

/// A document to look at: its id and what the API shows of it.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub id: String,
    pub source: Value,
}

/// What is searched, where OpenSearch would have an index of its own for it.
#[derive(Debug, Clone, Copy)]
pub struct Finder {
    /// What the documents are, in the plural, as a refusal names them.
    pub what: &'static str,
    /// What the names of fields may begin with, such as `monitor.`.
    pub prefix: &'static str,
    /// The fields that are searched by their words; all others only match as a whole.
    pub words: &'static [&'static str],
}

impl Finder {
    /// What `body`, a search, finds in `entries`: how many, and the page of them as positions.
    ///
    /// # Errors
    ///
    /// Why the search is refused: it uses a query or a part of a search that is not supported here.
    pub fn find(&self, body: &Value, entries: &[Entry]) -> Result<(usize, Vec<usize>), String> {
        let body = object(body, "search")?;
        if let Some(name) = ["aggs", "aggregations", "collapse", "search_after"]
            .iter()
            .find(|name| body.contains_key(**name))
        {
            return Err(self.unsupported(name));
        }
        let mut found = Vec::new();
        for (at, entry) in entries.iter().enumerate() {
            if body
                .get("query")
                .map_or(Ok(true), |query| self.matches(query, entry))?
            {
                found.push(at);
            }
        }
        let orders = self.orders(body.get("sort"))?;
        found.sort_by(|a, b| {
            let compared = orders.iter().map(|(field, descending)| {
                let value = |at: &usize| self.values(&entries[*at], field).into_iter().next();
                let order = compare(value(a).as_ref(), value(b).as_ref());
                if *descending { order.reverse() } else { order }
            });
            compared.fold(Ordering::Equal, Ordering::then)
        });
        let number = |name: &str, default: u64| {
            let value = body.get(name).map_or(Some(default), Value::as_u64);
            value
                .and_then(|value| usize::try_from(value).ok())
                .ok_or_else(|| format!("[{name}] must be a whole number"))
        };
        let (from, size) = (number("from", 0)?, number("size", 10)?);
        let total = found.len();
        Ok((total, found.into_iter().skip(from).take(size).collect()))
    }

    fn unsupported(&self, what: &str) -> String {
        format!(
            "[{what}] is not supported by Edgewit in a search over {}",
            self.what
        )
    }

    fn matches(&self, query: &Value, entry: &Entry) -> Result<bool, String> {
        let query = object(query, "query")?;
        let Some((kind, body)) = query.iter().next() else {
            return Ok(true);
        };
        let body = object(body, kind)?;
        match kind.as_str() {
            "match_all" => Ok(true),
            "match_none" => Ok(false),
            "bool" => self.bool(body, entry),
            "nested" => body
                .get("query")
                .map_or(Ok(true), |query| self.matches(query, entry)),
            "ids" => Ok(list(body, "values")?
                .iter()
                .any(|id| id.as_str() == Some(&entry.id))),
            "exists" => {
                let field = body
                    .get("field")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                Ok(!self.values(entry, field).is_empty())
            }
            "query_string" | "simple_query_string" => Ok(self.words(body, entry)),
            "term"
            | "terms"
            | "match"
            | "match_phrase"
            | "prefix"
            | "match_phrase_prefix"
            | "wildcard" => {
                let ignored = |name: &&String| !matches!(name.as_str(), "boost" | "_name");
                let field = body
                    .keys()
                    .find(ignored)
                    .ok_or_else(|| self.unsupported(kind))?;
                Ok(self.by_field(kind, field, &body[field], entry))
            }
            _ => Err(self.unsupported(kind)),
        }
    }

    fn bool(&self, body: &Fields, entry: &Entry) -> Result<bool, String> {
        let count = |name: &str| -> Result<(usize, usize), String> {
            let queries = match body.get(name) {
                None => &[],
                Some(Value::Array(queries)) => queries.as_slice(),
                Some(query) => std::slice::from_ref(query),
            };
            let mut found = 0;
            for query in queries {
                found += usize::from(self.matches(query, entry)?);
            }
            Ok((found, queries.len()))
        };
        let (must, filter, not) = (count("must")?, count("filter")?, count("must_not")?);
        let should = count("should")?;
        let is_alone = must.1 + filter.1 == 0 && should.1 > 0;
        let least = match body.get("minimum_should_match") {
            Some(least) => least
                .as_u64()
                .or_else(|| least.as_str()?.parse().ok())
                .and_then(|least| usize::try_from(least).ok())
                .ok_or_else(|| self.unsupported("minimum_should_match"))?,
            None => usize::from(is_alone),
        };
        Ok(must.0 == must.1 && filter.0 == filter.1 && not.0 == 0 && should.0 >= least)
    }

    /// Whether the field of a query has what it wants.
    fn by_field(&self, kind: &str, field: &str, wanted: &Value, entry: &Entry) -> bool {
        let wanted = match wanted {
            Value::Object(options) => ["value", "query", "wildcard"]
                .iter()
                .find_map(|name| options.get(*name))
                .unwrap_or(&Value::Null),
            _ => wanted,
        };
        let wanted: Vec<String> = match wanted {
            Value::Array(values) => values.iter().map(text).collect(),
            value => vec![text(value)],
        };
        let is_words = self.words.contains(&field.trim_start_matches(self.prefix));
        let found = self.values(entry, field);
        found.iter().any(|value| {
            let value = text(value);
            let tokens = tokens(&value);
            wanted.iter().any(|wanted| match kind {
                "match" if is_words => self::tokens(wanted)
                    .iter()
                    .any(|word| tokens.contains(word)),
                "match_phrase" | "match_phrase_prefix" if is_words => {
                    let phrase = self::tokens(wanted).join(" ");
                    let text = format!(" {} ", tokens.join(" "));
                    let end = if kind == "match_phrase" { " " } else { "" };
                    text.contains(&format!(" {phrase}{end}"))
                }
                "prefix" if is_words => tokens
                    .iter()
                    .any(|token| token.starts_with(wanted.as_str())),
                "prefix" | "match_phrase_prefix" => value.starts_with(wanted.as_str()),
                "wildcard" if is_words => tokens.iter().any(|token| fits(wanted, token)),
                "wildcard" => fits(wanted, &value),
                _ if is_words => tokens.contains(wanted),
                _ => value == *wanted,
            })
        })
    }

    /// Whether the words of the document have all those of a query string, which may have wildcards.
    fn words(&self, body: &Fields, entry: &Entry) -> bool {
        let query = body
            .get("query")
            .map(text)
            .unwrap_or_default()
            .to_lowercase();
        let fields = self.words.iter();
        let names: Vec<String> = fields
            .flat_map(|field| self.values(entry, field))
            .flat_map(|value| tokens(&text(&value)))
            .collect();
        let is_operator = |word: &&str| !matches!(*word, "and" | "or");
        query.split_whitespace().filter(is_operator).all(|word| {
            if word.contains('*') {
                return names.iter().any(|name| fits(word, name));
            }
            tokens(word).iter().all(|word| names.contains(word))
        })
    }

    /// The values of `field` in the document, through lists. Names may begin with the prefix, as in OpenSearch's index, and
    /// end in `.keyword`.
    fn values(&self, entry: &Entry, field: &str) -> Vec<Value> {
        let field = field.strip_prefix(self.prefix).unwrap_or(field);
        let field = field.strip_suffix(".keyword").unwrap_or(field);
        if field == "_id" {
            return vec![json!(entry.id)];
        }
        let mut found = vec![&entry.source];
        for name in field.split('.') {
            found = found
                .into_iter()
                .filter_map(|value| value.get(name))
                .collect();
            found = found
                .into_iter()
                .flat_map(|value| match value {
                    Value::Array(values) => values.iter().collect(),
                    value => vec![value],
                })
                .collect();
        }
        found
            .into_iter()
            .filter(|value| !value.is_null())
            .cloned()
            .collect()
    }

    /// The fields to sort by, and whether the last comes first.
    fn orders(&self, sort: Option<&Value>) -> Result<Vec<(String, bool)>, String> {
        let sorts = match sort {
            None | Some(Value::Null) => return Ok(Vec::new()),
            Some(Value::Array(sorts)) => sorts.iter().collect(),
            Some(sort) => vec![sort],
        };
        let mut orders = Vec::new();
        for sort in sorts {
            match sort {
                Value::String(field) => orders.push((field.clone(), false)),
                Value::Object(fields) => orders.extend(fields.iter().map(by_order)),
                _ => return Err(self.unsupported("sort")),
            }
        }
        Ok(orders)
    }
}

/// `value` as an object; `what` names it in the refusal.
fn object<'a>(value: &'a Value, what: &str) -> Result<&'a Fields, String> {
    let object = value.as_object();
    object.ok_or_else(|| format!("[{what}] must be an object"))
}

/// The entries of the list `name`; none without it.
fn list<'a>(fields: &'a Fields, name: &str) -> Result<&'a [Value], String> {
    match fields.get(name) {
        None | Some(Value::Null) => Ok(&[]),
        Some(Value::Array(values)) => Ok(values),
        Some(_) => Err(format!("[{name}] must be a list")),
    }
}

fn tokens(text: &str) -> Vec<String> {
    text.split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// Whether `text` is what `pattern` describes, where `*` is anything.
fn fits(pattern: &str, text: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or_default();
    let Some(mut rest) = text.strip_prefix(first) else {
        return false;
    };
    let mut parts: Vec<&str> = parts.collect();
    let Some(last) = parts.pop() else {
        return rest.is_empty();
    };
    for part in parts {
        let Some(at) = rest.find(part) else {
            return false;
        };
        rest = &rest[at + part.len()..];
    }
    rest.ends_with(last)
}

fn text(value: &Value) -> String {
    let text = value.as_str().map(str::to_owned);
    text.unwrap_or_else(|| value.to_string())
}

fn by_order((field, order): (&String, &Value)) -> (String, bool) {
    let order = order.get("order").unwrap_or(order);
    (field.clone(), order.as_str() == Some("desc"))
}

/// Numbers by size and texts by letters; what is not there comes last.
fn compare(a: Option<&Value>, b: Option<&Value>) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) => match (a.as_f64(), b.as_f64()) {
            (Some(a), Some(b)) => a.total_cmp(&b),
            _ => text(a).cmp(&text(b)),
        },
        (a, b) => b.is_some().cmp(&a.is_some()),
    }
}

/// The search answer that shows `hits` of `total`.
#[must_use]
pub fn answer(total: usize, hits: &[Value]) -> Value {
    json!({
        "took": 0,
        "timed_out": false,
        "_shards": {"total": 1, "successful": 1, "skipped": 0, "failed": 0},
        "hits": {
            "total": {"value": total, "relation": "eq"},
            "max_score": if hits.is_empty() { Value::Null } else { json!(1.0) },
            "hits": hits,
        },
    })
}

#[cfg(test)]
mod tests;
