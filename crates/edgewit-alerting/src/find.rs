//! Looking for alerts. The monitors are found by `edgewit-find`.

use serde_json::{Value, json};

use crate::Refusal;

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

#[cfg(test)]
mod tests;
