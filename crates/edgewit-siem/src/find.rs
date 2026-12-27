//! Looking for the findings and alerts of detectors, and how the API shows them.

use edgewit_alerting::find::Params;
use serde_json::{Value, json};

use crate::{Kind, Refusal, detector::time};

/// What alerts can be sorted by, and in which order.
const SORTS: &[&str] = &["start_time", "monitor_name.keyword", "state", "severity"];
const ORDERS: &[&str] = &["asc", "desc"];

/// The start of the ids of what threat intelligence finds, which Edgewit has none of.
const THREAT: &str = "threat";

/// Whose findings or alerts are asked for, by `detector_id` and `detectorType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Whose<'a> {
    One(&'a str),
    OfType(&'a str),
    All,
}

impl<'a> Whose<'a> {
    #[must_use]
    pub fn of(params: &'a [(String, String)]) -> Self {
        let params = Params(params);
        match (params.text("detector_id"), params.text("detectorType")) {
            (Some(id), _) => Self::One(id),
            (None, Some(log_type)) => Self::OfType(log_type),
            (None, None) => Self::All,
        }
    }

    /// Of the detectors `known`, by their ids and types, the ids of those that are asked for.
    ///
    /// # Errors
    ///
    /// None is.
    pub fn pick<'b>(
        self,
        known: impl Iterator<Item = (&'b str, &'b str)>,
    ) -> Result<Vec<&'b str>, Refusal> {
        let picked = known.filter(|(id, log_type)| match self {
            Self::One(asked) => *id == asked,
            Self::OfType(asked) => log_type.eq_ignore_ascii_case(asked),
            Self::All => true,
        });
        let picked: Vec<&str> = picked.map(|(id, _)| id).collect();
        if picked.is_empty() {
            let reason = match self {
                Self::One(_) => "Detector not found.",
                Self::OfType(_) => "No detectors found for provided type",
                Self::All => "No detectors found",
            };
            return Err(Refusal::new(404, Kind::Wrapped, reason));
        }
        Ok(picked)
    }
}

/// How `GET _plugins/_security_analytics/findings/_search` picks and sorts the findings of `detectors`, at the time `now`.
///
/// # Errors
///
/// `size` or `startIndex` is no number.
pub fn findings(
    params: &[(String, String)],
    detectors: &[&str],
    now: i64,
) -> Result<Value, Refusal> {
    let params = Params(params);
    let mut filter = vec![json!({"terms": {"monitor_id": detectors}})];
    if let Some(ids) = params.text("findingIds") {
        filter.push(json!({"terms": {"id": ids.split(',').collect::<Vec<_>>()}}));
    }
    if let Some(level) = params.text("severity") {
        filter.push(json!({"term": {"queries.tags": level}}));
    }
    if params
        .text("detectionType")
        .is_some_and(|kind| kind.eq_ignore_ascii_case(THREAT))
    {
        filter.push(json!({"match_none": {}}));
    }
    filter.extend(between(&params, "timestamp", now));
    filter.extend(params.words(&[
        "monitor_name",
        "monitor_id",
        "index",
        "related_doc_ids",
        "queries.name",
        "queries.tags",
    ]));
    Ok(params.search(&filter, "timestamp")?)
}

/// How `GET _plugins/_security_analytics/alerts` picks and sorts the alerts of `detectors`, at the time `now`.
///
/// # Errors
///
/// A parameter cannot be used.
pub fn alerts(params: &[(String, String)], detectors: &[&str], now: i64) -> Result<Value, Refusal> {
    let params = Params(params);
    let mut faults = Vec::new();
    for (name, known) in [("sortString", SORTS), ("sortOrder", ORDERS)] {
        if let Some(value) = params.text(name).filter(|value| !known.contains(value)) {
            let known = known.join(", ");
            faults.push(format!(
                "{name} [{value}] is not supported, supported values are [{known}]"
            ));
        }
    }
    let mut filter = vec![json!({"terms": {"monitor_id": detectors}})];
    for (one, many, field) in [
        ("severityLevel", "severityLevels", "severity"),
        ("alertState", "alertStates", "state"),
    ] {
        let one_of_all = params.text(one).filter(|value| *value != "ALL");
        if one_of_all.is_some() && params.text(many).is_some() {
            faults.push(format!("only one of {one} and {many} can be specified"));
        }
        if let Some(values) = params.text(many) {
            let values = values.split(',').map(|value| value.trim().to_uppercase());
            filter.push(json!({"terms": {field: values.collect::<Vec<_>>()}}));
        } else if let Some(value) = one_of_all {
            filter.push(json!({"term": {field: value}}));
        }
    }
    if !faults.is_empty() {
        let faults = faults
            .iter()
            .zip(1..)
            .map(|(fault, at)| format!(" {at}: {fault};"));
        let reason = format!("Validation Failed:{}", faults.collect::<String>());
        return Err(Refusal::new(400, Kind::Validation, reason));
    }
    filter.extend(between(&params, "start_time", now));
    filter.extend(params.words(&["monitor_name", "trigger_name"]));
    Ok(params.search(&filter, "start_time")?)
}

/// Those from `startTime` to `endTime`, when both are there. As in OpenSearch, what is no number is `now`.
fn between(params: &Params<'_>, field: &str, now: i64) -> Option<Value> {
    let time = |name| params.text(name).map(|text| text.parse().unwrap_or(now));
    let (start, end) = (time("startTime")?, time("endTime")?);
    Some(json!({"range": {field: {"gte": start, "lte": end}}}))
}

/// `finding`, which is kept, as the API shows it, with what its reader may see of its `documents`.
#[must_use]
pub fn finding(mut finding: Value, documents: &[Value]) -> Value {
    let mut take = |name: &str| finding[name].take();
    json!({
        "detectorId": take("monitor_id"),
        "id": take("id"),
        "related_doc_ids": take("related_doc_ids"),
        "index": take("index"),
        "queries": take("queries"),
        "timestamp": take("timestamp"),
        "document_list": documents,
    })
}

/// `alert`, which is kept, as the API shows it.
#[must_use]
pub fn alert(alert: &Value) -> Value {
    let mut shown = json!({"detector_id": alert["monitor_id"]});
    for name in [
        "id",
        "version",
        "schema_version",
        "trigger_id",
        "trigger_name",
        "finding_ids",
        "related_doc_ids",
        "state",
        "error_message",
        "alert_history",
        "severity",
        "action_execution_results",
    ] {
        shown[name] = alert[name].clone();
    }
    for name in [
        "start_time",
        "last_notification_time",
        "end_time",
        "acknowledged_time",
    ] {
        shown[name] = time(&alert[name]);
    }
    shown
}

#[cfg(test)]
mod tests;
