//! Looking for monitors and alerts.

use std::cmp::Ordering;

use serde_json::{Value, json};

use crate::{
    Refusal,
    fields::{Fields, list, object},
};

/// How `GET _plugins/_alerting/monitors/alerts` picks and sorts alerts, by the names of its parameters.
///
/// # Errors
///
/// `size` or `startIndex` is no number.
pub fn alerts(params: &[(String, String)]) -> Result<Value, Refusal> {
    let param = |name: &str| {
        let found = params.iter().find(|(known, _)| known == name);
        found
            .map(|(_, value)| value.as_str())
            .filter(|value| !value.is_empty())
    };
    let number = |name: &str, default: u64| {
        param(name).map_or(Ok(default), |text| {
            text.parse().map_err(|_| {
                Refusal::bad(format!(
                    "Failed to parse int parameter [{name}] with value [{text}]"
                ))
            })
        })
    };
    let mut filter = Vec::new();
    for (name, field) in [
        ("monitorId", "monitor_id"),
        ("alertState", "state"),
        ("severityLevel", "severity"),
    ] {
        if let Some(value) = param(name).filter(|value| *value != "ALL") {
            filter.push(json!({"term": {field: value}}));
        }
    }
    if let Some(text) = param("searchString") {
        filter.push(json!({"query_string": {
            "query": text,
            "default_operator": "and",
            "fields": ["monitor_name", "trigger_name"],
        }}));
    }
    let by = param("sortString").unwrap_or("monitor_name.keyword");
    let mut order = json!({"order": param("sortOrder").unwrap_or("asc")});
    if let Some(missing) = param("missing") {
        order["missing"] = json!(missing);
    }
    Ok(json!({
        "query": {"bool": {"filter": filter}},
        "sort": [{by: order}],
        "from": number("startIndex", 0)?,
        "size": number("size", 20)?,
        "version": true,
        "track_total_hits": true,
    }))
}

/// A monitor to look at: its id and what the API shows of it.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub id: String,
    pub source: Value,
}

/// What `body`, a search over monitors, finds in `entries`: how many, and the page of them as positions.
///
/// # Errors
///
/// It uses a query or a part of a search that is not supported here.
pub fn monitors(body: &Value, entries: &[Entry]) -> Result<(usize, Vec<usize>), Refusal> {
    let body = object(body, "search")?;
    if let Some(name) = ["aggs", "aggregations", "collapse", "search_after"]
        .iter()
        .find(|name| body.contains_key(**name))
    {
        return Err(unsupported(name));
    }
    let mut found = Vec::new();
    for (at, entry) in entries.iter().enumerate() {
        if body
            .get("query")
            .map_or(Ok(true), |query| matches(query, entry))?
        {
            found.push(at);
        }
    }
    let orders = orders(body.get("sort"))?;
    found.sort_by(|a, b| {
        let compared = orders.iter().map(|(field, descending)| {
            let value = |at: &usize| values(&entries[*at], field).into_iter().next();
            let order = compare(value(a).as_ref(), value(b).as_ref());
            if *descending { order.reverse() } else { order }
        });
        compared.fold(Ordering::Equal, Ordering::then)
    });
    let number = |name: &str, default: u64| {
        let value = body.get(name).map_or(Some(default), Value::as_u64);
        value
            .and_then(|value| usize::try_from(value).ok())
            .ok_or_else(|| Refusal::bad(format!("[{name}] must be a whole number")))
    };
    let (from, size) = (number("from", 0)?, number("size", 10)?);
    let total = found.len();
    Ok((total, found.into_iter().skip(from).take(size).collect()))
}

fn unsupported(what: &str) -> Refusal {
    Refusal::bad(format!(
        "[{what}] is not supported by Edgewit in a search over monitors"
    ))
}

fn matches(query: &Value, entry: &Entry) -> Result<bool, Refusal> {
    let query = object(query, "query")?;
    let Some((kind, body)) = query.iter().next() else {
        return Ok(true);
    };
    let body = object(body, kind)?;
    match kind.as_str() {
        "match_all" => Ok(true),
        "match_none" => Ok(false),
        "bool" => bool(body, entry),
        "nested" => body
            .get("query")
            .map_or(Ok(true), |query| matches(query, entry)),
        "ids" => Ok(list(body, "values")?
            .iter()
            .any(|id| id.as_str() == Some(&entry.id))),
        "exists" => {
            let field = body
                .get("field")
                .and_then(Value::as_str)
                .unwrap_or_default();
            Ok(!values(entry, field).is_empty())
        }
        "query_string" | "simple_query_string" => Ok(words(body, entry)),
        "term"
        | "terms"
        | "match"
        | "match_phrase"
        | "prefix"
        | "match_phrase_prefix"
        | "wildcard" => {
            let ignored = |name: &&String| !matches!(name.as_str(), "boost" | "_name");
            let field = body.keys().find(ignored).ok_or_else(|| unsupported(kind))?;
            Ok(by_field(kind, field, &body[field], entry))
        }
        _ => Err(unsupported(kind)),
    }
}

fn bool(body: &Fields, entry: &Entry) -> Result<bool, Refusal> {
    let count = |name: &str| -> Result<(usize, usize), Refusal> {
        let queries = match body.get(name) {
            None => &[],
            Some(Value::Array(queries)) => queries.as_slice(),
            Some(query) => std::slice::from_ref(query),
        };
        let mut found = 0;
        for query in queries {
            found += usize::from(matches(query, entry)?);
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
            .ok_or_else(|| unsupported("minimum_should_match"))?,
        None => usize::from(is_alone),
    };
    Ok(must.0 == must.1 && filter.0 == filter.1 && not.0 == 0 && should.0 >= least)
}

/// Whether the field of a query has what it wants.
fn by_field(kind: &str, field: &str, wanted: &Value, entry: &Entry) -> bool {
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
    let is_words = field.trim_start_matches("monitor.") == "name";
    let found = values(entry, field);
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

/// Whether the name has all the words of a query string, which may have wildcards.
fn words(body: &Fields, entry: &Entry) -> bool {
    let query = body
        .get("query")
        .map(text)
        .unwrap_or_default()
        .to_lowercase();
    let name = values(entry, "name").first().map(text).unwrap_or_default();
    let names = tokens(&name);
    let is_operator = |word: &&str| !matches!(*word, "and" | "or");
    query.split_whitespace().filter(is_operator).all(|word| {
        if word.contains('*') {
            return names.iter().any(|name| fits(word, name));
        }
        tokens(word).iter().all(|word| names.contains(word))
    })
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

/// The values of `field` in the monitor, through lists. Names may begin with `monitor.` as in OpenSearch's index, and
/// end in `.keyword`.
fn values(entry: &Entry, field: &str) -> Vec<Value> {
    let field = field.strip_prefix("monitor.").unwrap_or(field);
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
fn orders(sort: Option<&Value>) -> Result<Vec<(String, bool)>, Refusal> {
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
            _ => return Err(unsupported("sort")),
        }
    }
    Ok(orders)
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
