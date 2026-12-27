//! A Sigma rule: what it says about itself, and what it asks of a document.

use std::collections::BTreeSet;

use jiff::{civil::Date, tz::TimeZone};
use serde_json::{Map, Value, json};

use crate::{Refused, condition, detection, document::Document, expr::Expr, log_type::Fields};

/// The longest title, in characters, as in OpenSearch.
const LONGEST_TITLE: usize = 256;

const LEVELS: &[&str] = &["informational", "low", "medium", "high", "critical"];
const STATES: &[&str] = &[
    "stable",
    "experimental",
    "test",
    "deprecated",
    "unsupported",
];

#[derive(Debug, Clone)]
pub struct Rule {
    pub title: String,
    pub level: String,
    pub tags: Vec<String>,
    status: String,
    description: String,
    author: String,
    /// In milliseconds since 1970.
    date: i64,
    references: Vec<String>,
    false_positives: Vec<String>,
    /// One for each condition: any of them is enough.
    conditions: Vec<Expr>,
}

type Faults = Vec<(&'static str, String)>;

impl Rule {
    /// The rule that `text` writes in YAML; `common` has the names of its fields in the Elastic Common Schema.
    ///
    /// # Errors
    ///
    /// All that is wrong with it.
    pub fn parse(text: &str, common: &Fields) -> Result<Self, Refused> {
        let rule: Option<Value> = serde_saphyr::from_str(text).map_err(|err| {
            Refused::of("SigmaError", format!("The rule is not valid YAML: {err}"))
        })?;
        let Some(Value::Object(fields)) = rule else {
            return Err(Refused::of("SigmaError", "The rule must be a YAML mapping"));
        };
        let mut faults = Faults::new();
        if !fields.get("id").is_some_and(is_uuid) {
            let reason = match fields.get("id") {
                None => "Sigma rule identifier cannot be null",
                Some(_) => "Sigma rule identifier must be an UUID",
            };
            faults.push(("SigmaIdentifierError", reason.to_owned()));
        }
        let title = needed(&fields, "title", "SigmaTitleError", &mut faults);
        if title.chars().count() > LONGEST_TITLE || title.contains('\n') {
            let reason = format!("Sigma rule title can be max {LONGEST_TITLE} characters");
            faults.push(("SigmaTitleError", reason));
        }
        let level = one_of(&fields, "level", LEVELS, "SigmaLevelError", &mut faults);
        let status = one_of(&fields, "status", STATES, "SigmaStatusError", &mut faults);
        let description = needed(&fields, "description", "SigmaDescriptionError", &mut faults);
        let author = needed(&fields, "author", "SigmaAuthorError", &mut faults);
        let written = needed(&fields, "date", "SigmaDateError", &mut faults);
        let date = date(&written).unwrap_or_else(|| {
            if !written.is_empty() {
                let reason =
                    format!("Rule date {written} is invalid, must be yyyy/mm/dd or yyyy-mm-dd");
                faults.push(("SigmaDateError", reason));
            }
            0
        });
        if !fields.get("logsource").is_some_and(Value::is_object) {
            let reason = "Sigma rule must have a log source".to_owned();
            faults.push(("SigmaLogsourceError", reason));
        }
        let conditions = conditions(fields.get("detection"), common).unwrap_or_else(|refused| {
            faults.extend(refused.0);
            Vec::new()
        });
        if !faults.is_empty() {
            return Err(Refused(faults));
        }
        Ok(Self {
            title,
            level,
            tags: texts(&fields, "tags"),
            status,
            description,
            author,
            date,
            references: texts(&fields, "references"),
            false_positives: texts(&fields, "falsepositives"),
            conditions,
        })
    }

    /// Whether `document` is what it looks for.
    #[must_use]
    pub fn matches(&self, document: Document<'_>) -> bool {
        self.conditions.iter().any(|one| one.matches(document))
    }

    /// The query strings of its conditions, as OpenSearch shows them.
    #[must_use]
    pub fn queries(&self) -> Vec<String> {
        self.conditions.iter().map(Expr::query).collect()
    }

    /// The names of the fields that it asks for.
    #[must_use]
    pub fn fields(&self) -> BTreeSet<&str> {
        self.conditions.iter().flat_map(Expr::fields).collect()
    }

    /// What the API answers to who writes it as `text`, for logs of the type `category`.
    #[must_use]
    pub fn render(&self, category: &str, text: &str) -> Value {
        json!({
            "category": category,
            "title": self.title,
            "log_source": "",
            "description": self.description,
            "tags": listed(&self.tags),
            "references": listed(&self.references),
            "level": self.level,
            "false_positives": listed(&self.false_positives),
            "author": self.author,
            "status": self.status,
            "last_update_time": shown(self.date),
            "rule": text,
        })
    }

    /// What a search finds: [`Self::render`] with what it was made into.
    #[must_use]
    pub fn source(&self, category: &str, text: &str) -> Value {
        let mut source = self.render(category, text);
        source["queries"] = listed(self.queries());
        source["query_field_names"] = listed(self.fields());
        source["aggregationQueries"] = json!([]);
        source
    }
}

/// `texts` as OpenSearch keeps lists.
fn listed(texts: impl IntoIterator<Item = impl AsRef<str>>) -> Value {
    let texts = texts.into_iter();
    texts.map(|text| json!({"value": text.as_ref()})).collect()
}

fn conditions(detection: Option<&Value>, common: &Fields) -> Result<Vec<Expr>, Refused> {
    let detection = detection.and_then(Value::as_object).ok_or_else(|| {
        let reason = "Sigma rule must have a detection definitions";
        Refused::of("SigmaDetectionError", reason)
    })?;
    let parts = detection
        .iter()
        .filter(|(name, _)| !matches!(name.as_str(), "condition" | "timeframe"))
        .map(|(name, part)| Ok((name.clone(), detection::parse(part, common)?)));
    let parts: Vec<(String, Expr)> = parts.collect::<Result<_, Refused>>()?;
    let written = match detection.get("condition") {
        Some(Value::Array(written)) => written.as_slice(),
        Some(written) => std::slice::from_ref(written),
        None => &[],
    };
    if written.is_empty() {
        let reason = "Sigma rule must contain at least one condition";
        return Err(Refused::of("SigmaConditionError", reason));
    }
    let read = written.iter();
    read.map(|written| condition::parse(&text_of(written), &parts))
        .collect()
}

/// The field `name`, which has to be there.
fn needed(
    fields: &Map<String, Value>,
    name: &str,
    kind: &'static str,
    faults: &mut Faults,
) -> String {
    let value = fields.get(name).map(text_of).unwrap_or_default();
    if value.is_empty() {
        faults.push((kind, format!("Sigma rule {name} cannot be null")));
    }
    value
}

/// The field `name`, which is one of `known` in any case.
fn one_of(
    fields: &Map<String, Value>,
    name: &str,
    known: &[&str],
    kind: &'static str,
    faults: &mut Faults,
) -> String {
    let value = needed(fields, name, kind, faults).to_lowercase();
    if !value.is_empty() && !known.contains(&value.as_str()) {
        faults.push((kind, format!("Value of {name} not correct")));
    }
    value
}

/// The texts of the list `name`, or its one text.
fn texts(fields: &Map<String, Value>, name: &str) -> Vec<String> {
    match fields.get(name) {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(texts)) => texts.iter().map(text_of).collect(),
        Some(text) => vec![text_of(text)],
    }
}

fn text_of(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn is_uuid(value: &Value) -> bool {
    let parts = value.as_str().map(|text| text.split('-'));
    let lengths = parts.map(|parts| {
        let length = |part: &str| {
            let is_hex = part.bytes().all(|byte| byte.is_ascii_hexdigit());
            is_hex.then_some(part.len())
        };
        parts.map(length).collect::<Option<Vec<usize>>>()
    });
    lengths.flatten() == Some(vec![8, 4, 4, 4, 12])
}

/// The first moment of the day `written` as `2026/01/02` or `2026-01-02`, in milliseconds since 1970.
fn date(written: &str) -> Option<i64> {
    let mut parts = written.split(['/', '-']).map(str::trim);
    let year = parts.next()?.parse().ok()?;
    let month = parts.next()?.parse().ok()?;
    let day = parts.next()?.parse().ok()?;
    let date = Date::new(year, month, day).ok()?;
    let start = TimeZone::UTC.to_timestamp(date.at(0, 0, 0, 0)).ok()?;
    parts.next().is_none().then(|| start.as_millisecond())
}

/// `at` as OpenSearch shows a time.
fn shown(at: i64) -> String {
    let at = jiff::Timestamp::from_millisecond(at).unwrap_or_default();
    format!("{at:.3}")
}

#[cfg(test)]
mod tests;
