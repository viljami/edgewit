//! `_plugins/_directquery/_query/{source}`: a query in the language of Prometheus, as it is.
//! <https://docs.opensearch.org/3.10/sql-and-ppl/direct-query/>

use serde_json::{Map, Value};

use crate::Fault;

/// What a request asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
    /// The source, where the body names one instead of the path.
    pub source: Option<String>,
    pub session: Option<String>,
    /// The API of Prometheus that answers it: `query` or `query_range`.
    pub api: &'static str,
    pub pairs: Vec<(&'static str, String)>,
}

fn unread(why: &str) -> Fault {
    Fault::bad(format!(
        "Error while parsing the direct query request: {why}"
    ))
}

/// The text `name` of `given`.
fn text(given: &Map<String, Value>, name: &str) -> Result<Option<String>, Fault> {
    match given.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone())),
        Some(_) => Err(unread(&format!("[{name}] must be a text"))),
    }
}

/// The whole number `name` of `given`, which a text can hold.
fn whole(given: &Map<String, Value>, name: &str) -> Result<Option<i32>, Fault> {
    let Some(value) = given.get(name) else {
        return Ok(None);
    };
    let text = value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned);
    let read = text.parse().map(Some);
    read.map_err(|_| unread(&format!("For input string: \"{text}\"")))
}

/// The seconds that `text` says.
fn seconds(text: &str, wrong: &str) -> Result<i64, Fault> {
    let why = || Fault::bad(format!("Invalid time format: {wrong}"));
    text.parse().map_err(|_| why())
}

/// A text of `options`, or what is missing without it.
fn needed(text: Option<String>, missing: &str) -> Result<String, Fault> {
    let text = text.filter(|text| !text.is_empty());
    text.ok_or_else(|| Fault::bad(missing))
}

impl Query {
    /// What the body `given` asks.
    ///
    /// # Errors
    ///
    /// A body without a query, and options that do not say of which time.
    pub fn read(given: &Map<String, Value>) -> Result<Self, Fault> {
        let query = text(given, "query")?;
        let language = text(given, "language")?;
        if let Some(language) = &language
            && !["promql", "sql"].contains(&language.to_lowercase().as_str())
        {
            return Err(unread(&format!("Invalid languageType: {language}")));
        }
        let limits = [
            ("limit", whole(given, "maxResults")?),
            ("timeout", whole(given, "timeout")?),
        ];
        let none = Map::new();
        let options = match given.get("options") {
            Some(Value::Object(options)) => options,
            None | Some(Value::Null) => &none,
            Some(_) => return Err(unread("[options] must be an object")),
        };
        let kind = text(options, "queryType")?;
        let is_range = match kind.as_deref().map(str::to_lowercase).as_deref() {
            None => None,
            Some("range") => Some(true),
            Some("instant") => Some(false),
            Some(_) => {
                let kind = kind.unwrap_or_default();
                return Err(unread(&format!("Unknown query type: {kind}")));
            }
        };
        let [start, end, step, time] =
            ["start", "end", "step", "time"].map(|name| text(options, name));
        let query = needed(query, "Query is required")?;
        let language = needed(language, "Language type is required")?;
        if !language.eq_ignore_ascii_case("promql") {
            return Err(Fault::bad(format!(
                "A Prometheus data source is asked in [promql], not in [{language}]"
            )));
        }
        let Some(is_range) = is_range else {
            return Err(Fault::bad(
                "Prometheus options are required for PROMQL queries",
            ));
        };
        let mut pairs = vec![("query", query)];
        if is_range {
            let missing = "Start and end times are required for range queries";
            let (start, end) = (needed(start?, missing)?, needed(end?, missing)?);
            let step = needed(step?, "Step parameter is required for range queries")?;
            let wrong = "start and end must be numeric timestamps";
            let (from, to) = (seconds(&start, wrong)?, seconds(&end, wrong)?);
            if to <= from {
                return Err(Fault::bad("End time must be after start time"));
            }
            pairs.extend([("start", start), ("end", end), ("step", step)]);
        } else {
            let time = needed(time?, "Time parameter is required for instant queries")?;
            seconds(&time, "time must be a numeric timestamp")?;
            pairs.push(("time", time));
        }
        let limits = limits.into_iter();
        pairs.extend(limits.filter_map(|(name, most)| Some((name, most?.to_string()))));
        Ok(Self {
            source: text(given, "datasource")?,
            session: text(given, "sessionId")?,
            api: if is_range { "query_range" } else { "query" },
            pairs,
        })
    }
}

#[cfg(test)]
mod tests;
