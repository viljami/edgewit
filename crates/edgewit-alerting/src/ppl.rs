//! Monitors that ask with a PPL query (ADR 0459): what fires their triggers, and the rows that they find.
//! <https://docs.opensearch.org/3.10/observing-your-data/alerting/ppl-monitors/>

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use crate::{
    Refusal,
    fields::{Fields, list, text},
    limits::Limits,
    monitor::Input,
    trigger::{Trigger, When},
};

/// The first release whose nodes run such monitors.
pub const SINCE: (u64, u64) = (30, 2);

/// The name of the input, and of the triggers.
pub const INPUT: &str = "ppl_input";
pub const TRIGGER: &str = "ppl_trigger";

const COUNT: &str = "number_of_results";
const CUSTOM: &str = "custom";

const TOO_LARGE: &str = "The PPL Query results were too large and thus excluded.";

/// When a trigger fires.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Condition {
    /// The query finds so many rows.
    Count { sign: Sign, value: i64 },
    /// The query finds a row with this behind it, a `where` command.
    Custom(String),
}

/// How the number of rows compares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sign {
    Greater,
    GreaterOrEqual,
    Less,
    LessOrEqual,
    Equal,
    NotEqual,
}

const SIGNS: [(&str, Sign); 6] = [
    (">", Sign::Greater),
    (">=", Sign::GreaterOrEqual),
    ("<", Sign::Less),
    ("<=", Sign::LessOrEqual),
    ("==", Sign::Equal),
    ("!=", Sign::NotEqual),
];

impl Sign {
    fn name(self) -> &'static str {
        let found = SIGNS.iter().find(|(_, sign)| *sign == self);
        found.map_or("", |(name, _)| name)
    }

    fn holds(self, found: i64, value: i64) -> bool {
        match self {
            Self::Greater => found > value,
            Self::GreaterOrEqual => found >= value,
            Self::Less => found < value,
            Self::LessOrEqual => found <= value,
            Self::Equal => found == value,
            Self::NotEqual => found != value,
        }
    }
}

/// The refusal of `value` for the field `name`, which takes only `known`.
fn unknown(name: &str, value: &str, known: &[&str]) -> Refusal {
    let known = known.join(", ");
    Refusal::bad(format!(
        "Invalid value for {name}: {value}. Supported values are [{known}]"
    ))
}

impl Condition {
    /// The condition in the `fields` of a trigger.
    ///
    /// # Errors
    ///
    /// A field is missing, does not belong to the type, or cannot be used.
    pub fn parse(fields: &Fields) -> Result<Self, Refusal> {
        let kind = text(fields, "type")?;
        let kind = kind.ok_or_else(|| Refusal::bad("Trigger condition type must be included"))?;
        let sign = text(fields, "num_results_condition")?.map(|written| {
            let found = SIGNS.iter().find(|(name, _)| *name == written);
            let names = SIGNS.map(|(name, _)| name);
            found
                .map(|(_, sign)| *sign)
                .ok_or_else(|| unknown("num_results_condition", &written, &names))
        });
        let (sign, value) = (sign.transpose()?, number(fields, "num_results_value")?);
        let custom = text(fields, "custom_condition")?;
        let is_there = |name: &str, there: bool| {
            let what = if there { "must" } else { "must not" };
            Refusal::bad(format!(
                "if trigger condition is of type {kind}, {name} {what} be included."
            ))
        };
        match kind.as_str() {
            COUNT => {
                let sign = sign.ok_or_else(|| is_there("num_results_condition", true))?;
                let value = value.ok_or_else(|| is_there("num_results_value", true))?;
                if custom.is_some() {
                    return Err(is_there("custom_condition", false));
                }
                if value < 0 {
                    return Err(Refusal::bad(
                        "Number of results to check for cannot be negative.",
                    ));
                }
                Ok(Self::Count { sign, value })
            }
            CUSTOM => {
                let custom = custom.ok_or_else(|| is_there("custom_condition", true))?;
                if sign.is_some() {
                    return Err(is_there("num_results_condition", false));
                }
                if value.is_some() {
                    return Err(is_there("num_results_value", false));
                }
                Ok(Self::Custom(custom))
            }
            other => Err(unknown("type", other, &[COUNT, CUSTOM])),
        }
    }

    /// Adds it to the fields of its trigger.
    pub(crate) fn render(&self, fields: &mut Map<String, Value>) {
        match self {
            Self::Count { sign, value } => {
                fields.insert("type".to_owned(), json!(COUNT));
                fields.insert("num_results_condition".to_owned(), json!(sign.name()));
                fields.insert("num_results_value".to_owned(), json!(value));
            }
            Self::Custom(condition) => {
                fields.insert("type".to_owned(), json!(CUSTOM));
                fields.insert("custom_condition".to_owned(), json!(condition));
            }
        }
    }
}

/// The whole number `name`; a text counts as its number, and a fraction is cut off, as in OpenSearch.
fn number(fields: &Fields, name: &str) -> Result<Option<i64>, Refusal> {
    let Some(written) = text(fields, name)? else {
        return Ok(None);
    };
    let whole = written
        .split_once('.')
        .map_or(written.as_str(), |(whole, part)| {
            let is_number = !part.is_empty() && part.bytes().all(|digit| digit.is_ascii_digit());
            if is_number { whole } else { &written }
        });
    let number = whole.parse().map(Some);
    number.map_err(|_| Refusal::bad(format!("For input string: \"{written}\"")))
}

/// Refuses what is too long in the names of the trigger `fields`, with its `id` and `name`, or no field of one.
pub(crate) fn check(fields: &Fields, trigger: &Trigger) -> Result<(), Refusal> {
    const FIELDS: [&str; 8] = [
        "id",
        "name",
        "severity",
        "actions",
        "type",
        "num_results_condition",
        "num_results_value",
        "custom_condition",
    ];
    if let Some(name) = fields.keys().find(|name| !FIELDS.contains(&name.as_str())) {
        return Err(Refusal::bad(format!(
            "Unexpected field when parsing PPL Trigger: {name}"
        )));
    }
    let long = |what: &str, most: usize| {
        Err(Refusal::bad(format!(
            "{what} too long, length must be less than {most}."
        )))
    };
    if length(&trigger.id) > 20 {
        return long("Trigger ID", 20);
    }
    if length(&trigger.name) > 100 {
        return long("Trigger name", 100);
    }
    for action in &trigger.actions {
        if length(&action.name) > 100 {
            return long(&format!("Name of action with ID {}", action.id), 100);
        }
        if length(&action.channel) > 512 {
            return long(&format!("Channel ID of action with ID {}", action.id), 512);
        }
        if action.channel.is_empty() {
            return Err(Refusal::bad("Channel ID should not be empty."));
        }
    }
    Ok(())
}

/// How long Java says `text` is.
fn length(text: &str) -> usize {
    text.encode_utf16().count()
}

/// The query among the `inputs` of a monitor.
pub(crate) fn input(monitor: &Fields) -> Result<Input, Refusal> {
    let Some(input) = list(monitor, "inputs")?.first() else {
        return Err(Refusal::bad(
            "Exactly 1 PPL query must be specified for PPL Monitor",
        ));
    };
    let Some(asked) = input.get(INPUT).and_then(Value::as_object) else {
        let names = input.as_object().and_then(|input| input.keys().next());
        return Err(Refusal::bad(format!(
            "Unsupported input [{}] for PPL Monitor",
            names.map_or("", String::as_str)
        )));
    };
    match text(asked, "query_language")?.as_deref() {
        None | Some("ppl") => {}
        Some("sql") => {
            return Err(Refusal::bad(
                "SQL queries are not supported. Please use a PPL query.",
            ));
        }
        Some(other) => {
            let refusal = unknown("query_language", other, &["ppl", "sql"]);
            return Err(Refusal {
                status: 500,
                cause: "org.opensearch.commons.alerting.util.AlertingException",
                ..refusal
            });
        }
    }
    let query = text(asked, "query")?;
    let query = query.ok_or_else(|| Refusal::bad("Required value was null."))?;
    Ok(Input::Ppl { query })
}

/// Refuses `triggers` over `query` that the settings do not allow.
///
/// # Errors
///
/// There are too many, one counts more rows than are looked at, or a text is too long.
pub fn allowed(query: &str, triggers: &[Trigger], limits: &Limits) -> Result<(), Refusal> {
    if triggers.len() > limits.ppl_triggers {
        // The gap is where OpenSearch has the id of the monitor, which has none yet.
        return Err(Refusal::bad(format!(
            "PPL Monitor  has too many triggers. Max allowed triggers is {}.",
            limits.ppl_triggers
        )));
    }
    let too_long = |text: &str, most: usize, what: &str| {
        let refusal = || {
            Refusal::bad(format!(
                "Notification {what} source cannot exceed length: {most}"
            ))
        };
        (length(text) <= most).then_some(()).ok_or_else(refusal)
    };
    for trigger in triggers {
        if let When::Ppl(Condition::Count { value, .. }) = &trigger.when
            && usize::try_from(*value).is_ok_and(|value| value > limits.ppl_rows)
        {
            return Err(Refusal::bad(format!(
                "Trigger {} checks for number of results threshold of {value}, but PPL Alerting is configured only to \
                 retrieve {} query results maximum. Please lower the number of results value to one below this maximum \
                 value, or adjust the cluster setting: {}",
                trigger.id,
                limits.ppl_rows,
                crate::limits::PPL_ROWS
            )));
        }
        for action in &trigger.actions {
            if let Some(subject) = &action.subject {
                too_long(&subject.source, limits.ppl_subject, "subject")?;
            }
            too_long(&action.message.source, limits.ppl_message, "message")?;
        }
    }
    if length(query) > limits.ppl_query {
        return Err(Refusal::bad(format!(
            "PPL Query length must be at most {} but was {}",
            limits.ppl_query,
            length(query)
        )));
    }
    Ok(())
}

/// The queries that a monitor asks, each for at most `most` rows: its own, and that of each trigger with a condition of its
/// own.
///
/// # Errors
///
/// A condition is no `where` command.
pub fn queries(query: &str, triggers: &[Trigger], most: usize) -> Result<Vec<String>, Refusal> {
    let mut queries = vec![limited(query, most)];
    for trigger in triggers {
        let When::Ppl(Condition::Custom(condition)) = &trigger.when else {
            continue;
        };
        if !is_where(condition) {
            return Err(Refusal::bad(format!(
                "Custom condition for trigger {} is invalid, custom condition must be a valid PPL where statement.",
                trigger.name
            )));
        }
        queries.push(narrowed(query, condition, most));
    }
    Ok(queries)
}

/// Whether `condition` starts as a `where` command, in one line.
fn is_where(condition: &str) -> bool {
    let rest = condition.trim_ascii_start().strip_prefix("where");
    rest.is_some_and(|rest| {
        let asked = rest.trim_ascii_start();
        asked.len() < rest.len() && !asked.is_empty() && !asked.contains(['\n', '\r'])
    })
}

/// `query` with at most `most` rows.
#[must_use]
pub fn limited(query: &str, most: usize) -> String {
    format!("{query} | head {most}")
}

/// The rows of `query` that `condition` leaves, at most `most`.
#[must_use]
pub fn narrowed(query: &str, condition: &str, most: usize) -> String {
    limited(&format!("{query} | {condition}"), most)
}

/// The rows that a query found.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Rows {
    pub count: i64,
    /// Each as an object with its columns; one that says so when they are too large.
    pub rows: Vec<Value>,
}

impl Rows {
    /// Those of the answer of `_plugins/_ppl`, unless that is longer than `most`.
    #[must_use]
    pub fn read(answer: &Value, most: usize) -> Self {
        let rows = answer["datarows"].as_array().map_or(&[][..], Vec::as_slice);
        let count = answer["total"].as_i64();
        let count = count.or_else(|| i64::try_from(rows.len()).ok());
        let count = count.unwrap_or(i64::MAX);
        if length(&answer.to_string()) > most {
            return Self {
                count,
                rows: vec![json!({"message": TOO_LARGE})],
            };
        }
        let columns = answer["schema"].as_array().into_iter().flatten();
        let columns: Vec<&str> = columns
            .filter_map(|column| column["name"].as_str())
            .collect();
        let named = |row: &Value| -> Value {
            let values = row.as_array().into_iter().flatten().cloned();
            let row = columns.iter().map(|name| (*name).to_owned()).zip(values);
            Value::Object(row.collect())
        };
        Self {
            count,
            rows: rows.iter().map(named).collect(),
        }
    }
}

/// What a run of a monitor found, or why it found nothing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Answers {
    /// The rows of the monitor's own query. Not asked for, and none, when every trigger has a condition of its own.
    pub all: Option<Rows>,
    /// By the ids of the triggers with a condition of their own.
    pub narrowed: BTreeMap<String, Result<Rows, String>>,
}

impl Answers {
    /// Whether `trigger` fires on them for `condition`, and the rows that it is about.
    pub(crate) fn judge(
        &self,
        trigger: &str,
        condition: &Condition,
    ) -> (Result<bool, String>, &[Value]) {
        match condition {
            Condition::Count { sign, value } => match &self.all {
                Some(all) => (Ok(sign.holds(all.count, *value)), &all.rows),
                None => (
                    Err(format!(
                        "Did not receive a number of results from PPL query execution: {trigger}"
                    )),
                    &[],
                ),
            },
            Condition::Custom(_) => match self.narrowed.get(trigger) {
                Some(Ok(found)) => (Ok(found.count > 0), &found.rows),
                Some(Err(why)) => (Err(why.clone()), &[]),
                None => (Ok(false), &[]),
            },
        }
    }
}

#[cfg(test)]
mod tests;
