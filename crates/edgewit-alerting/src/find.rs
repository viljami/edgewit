//! Looking for alerts and findings. The monitors are found by `edgewit-find`.

use serde_json::{Value, json};

use crate::{Refusal, alert::State};

/// The parameters of a request.
pub struct Params<'a>(pub &'a [(String, String)]);

impl<'a> Params<'a> {
    /// The parameter `name`, unless it is empty.
    #[must_use]
    pub fn text(&self, name: &str) -> Option<&'a str> {
        let found = self.0.iter().find(|(known, _)| known == name);
        found
            .map(|(_, value)| value.as_str())
            .filter(|value| !value.is_empty())
    }

    fn number(&self, name: &str, default: u64) -> Result<u64, Refusal> {
        self.text(name).map_or(Ok(default), |text| {
            text.parse().map_err(|_| {
                Refusal::bad(format!(
                    "Failed to parse int parameter [{name}] with value [{text}]"
                ))
            })
        })
    }

    /// The search for what `filter` says, sorted by the field `by` unless `sortString` names one.
    ///
    /// # Errors
    ///
    /// `size` or `startIndex` is no number.
    pub fn search(&self, filter: &[Value], by: &str) -> Result<Value, Refusal> {
        let by = self.text("sortString").unwrap_or(by);
        let mut order = json!({"order": self.text("sortOrder").unwrap_or("asc")});
        if let Some(missing) = self.text("missing") {
            order["missing"] = json!(missing);
        }
        Ok(json!({
            "query": {"bool": {"filter": filter}},
            "sort": [{by: order}],
            "from": self.number("startIndex", 0)?,
            "size": self.number("size", 20)?,
            "version": true,
            "track_total_hits": true,
        }))
    }

    /// Those with all words of `searchString` in `fields`.
    #[must_use]
    pub fn words(&self, fields: &[&str]) -> Option<Value> {
        let text = self.text("searchString")?;
        Some(json!({"query_string": {
            "query": text,
            "default_operator": "and",
            "fields": fields,
        }}))
    }
}

/// How `GET _plugins/_alerting/monitors/alerts` picks and sorts alerts, by the names of its parameters.
///
/// # Errors
///
/// `size` or `startIndex` is no number.
pub fn alerts(params: &[(String, String)]) -> Result<Value, Refusal> {
    let params = Params(params);
    let mut filter = Vec::new();
    for (name, field) in [
        ("monitorId", "monitor_id"),
        ("alertState", "state"),
        ("severityLevel", "severity"),
    ] {
        if let Some(value) = params.text(name).filter(|value| *value != "ALL") {
            filter.push(json!({"term": {field: value}}));
        }
    }
    // Those of workflows, and those that monitors only noted for one.
    let others = json!([{"term": {"monitor_id": ""}}, {"term": {"state": State::Audit}}]);
    filter.push(json!({"bool": {"must_not": others}}));
    filter.extend(params.words(&["monitor_name", "trigger_name"]));
    params.search(&filter, "monitor_name.keyword")
}

/// How `GET _plugins/_alerting/workflows/alerts` picks and sorts the alerts of workflows.
///
/// # Errors
///
/// Those of [`alerts`].
pub fn of_workflows(params: &[(String, String)]) -> Result<Value, Refusal> {
    let params = Params(params);
    let mut filter = vec![json!({"term": {"monitor_id": ""}})];
    for (name, field) in [
        ("workflowIds", "workflow_id"),
        ("alertIds", "id"),
        ("alertState", "state"),
        ("severityLevel", "severity"),
    ] {
        if let Some(text) = params.text(name).filter(|text| *text != "ALL") {
            let values: Vec<&str> = text.split(',').collect();
            filter.push(json!({"terms": {field: values}}));
        }
    }
    filter.extend(params.words(&["workflow_name", "trigger_name"]));
    params.search(&filter, "monitor_name.keyword")
}

/// How `GET _plugins/_alerting/findings/_search` picks and sorts findings.
///
/// # Errors
///
/// Those of [`alerts`].
pub fn findings(params: &[(String, String)]) -> Result<Value, Refusal> {
    let params = Params(params);
    let mut filter = Vec::new();
    if let Some(id) = params.text("findingId") {
        filter.push(json!({"term": {"id": id}}));
    }
    filter.extend(params.words(&[
        "monitor_name",
        "monitor_id",
        "index",
        "related_doc_ids",
        "queries.name",
        "queries.tags",
    ]));
    params.search(&filter, "id")
}

#[cfg(test)]
mod tests;
