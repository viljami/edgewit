//! Correlations: rules that say which findings belong together ([`Rule`]), the pairs that come of them ([`pairs`]), and
//! how those are looked for and shown ([`linked`]).

mod linked;
mod pairs;

use edgewit_alerting::fields::{Fields, list, object, text};
use serde_json::{Value, json};

pub use linked::{Near, asked, between, listed};
pub use pairs::{Found, MOST_FOUND, Pair, Place, Side, candidates, pairs};

use crate::{Kind, Refusal};

/// The first release with correlations.
pub const SINCE: (u64, u64) = (25, 10);

/// The start of the names of the indices with the pairs of each month.
pub const HISTORY: &str = ".opensearch-sap-correlation-history-";

/// How far apart two findings may be without a `time_window`, in milliseconds.
const WINDOW: i64 = 5 * 60 * 1000;

/// The most queries that a rule has: each is a search whenever a detector finds something.
const MAX_QUERIES: usize = 10;

/// Which findings belong together: those whose documents its queries find, no further apart than its window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    pub name: String,
    pub queries: Vec<Query>,
    /// In milliseconds.
    pub window: i64,
}

/// What a rule looks for in the logs of one type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
    pub index: String,
    /// The type of the logs.
    pub category: String,
    /// What the documents have to match, as a `query_string`.
    pub query: Option<String>,
    /// The field whose value the documents share with those of the other queries that have one.
    pub field: Option<String>,
}

impl Rule {
    /// The rule in a request.
    ///
    /// # Errors
    ///
    /// A field is missing or cannot be used, or it needs something that Edgewit does not have.
    pub fn parse(body: &Value) -> Result<Self, Refusal> {
        let fields = object(body, "correlation rule")?;
        let name = text(fields, "name")?.unwrap_or_default();
        let is_known = |one: char| one.is_ascii_alphanumeric() || " _,-.".contains(one);
        if !(5..=50).contains(&name.len()) || !name.chars().all(is_known) {
            return Err(invalid(
                "the name of a correlation rule has 5 to 50 letters, digits, spaces and [_,-.]",
            ));
        }
        if fields.get("trigger").is_some_and(|value| !value.is_null()) {
            return Err(Refusal::bad(
                "[trigger] is not supported by Edgewit: a correlation rule makes no alerts",
            ));
        }
        let queries = list(fields, "correlate")?;
        if queries.len() > MAX_QUERIES {
            return Err(invalid(&format!(
                "a correlation rule has at most {MAX_QUERIES} queries"
            )));
        }
        Ok(Self {
            name,
            queries: queries.iter().map(Query::parse).collect::<Result<_, _>>()?,
            window: window(fields)?,
        })
    }

    /// As it is kept, and as the API shows it.
    #[must_use]
    pub fn source(&self) -> Value {
        json!({
            "name": self.name,
            "correlate": self.queries.iter().map(Query::render).collect::<Value>(),
            "time_window": self.window,
            "trigger": null,
        })
    }
}

impl Query {
    fn parse(body: &Value) -> Result<Self, Refusal> {
        let fields = object(body, "correlate")?;
        let needed = |name: &str| {
            text(fields, name)?
                .ok_or_else(|| invalid(&format!("a query of a correlation rule has no [{name}]")))
        };
        let parsed = Self {
            index: needed("index")?,
            category: needed("category")?.to_lowercase(),
            query: text(fields, "query")?.filter(|query| !query.is_empty()),
            field: text(fields, "field")?.filter(|field| !field.is_empty()),
        };
        if parsed.query.is_none() && parsed.field.is_none() {
            return Err(invalid(
                "a query of a correlation rule needs a [query] or a [field]",
            ));
        }
        Ok(parsed)
    }

    fn render(&self) -> Value {
        let mut shown = json!({"index": self.index, "category": self.category});
        for (name, value) in [("query", &self.query), ("field", &self.field)] {
            if let Some(value) = value {
                shown[name] = json!(value);
            }
        }
        shown
    }

    /// The search for those of the documents `ids` that it is about.
    #[must_use]
    pub fn search(&self, ids: &[&str]) -> Value {
        let mut filter = vec![json!({"ids": {"values": ids}})];
        if let Some(query) = &self.query {
            filter.push(json!({"query_string": {"query": query}}));
        }
        if let Some(field) = &self.field {
            filter.push(json!({"exists": {"field": field}}));
        }
        json!({
            "size": MOST_FOUND,
            "_source": false,
            "track_total_hits": false,
            "query": {"bool": {"filter": filter}},
            "fields": self.field.iter().collect::<Vec<_>>(),
        })
    }
}

/// The `time_window` in milliseconds.
fn window(fields: &Fields) -> Result<i64, Refusal> {
    let window = text(fields, "time_window")?;
    window.map_or(Ok(WINDOW), |window| {
        window
            .parse()
            .map_err(|_| Refusal::bad(format!("For input string: \"{window}\"")))
    })
}

fn invalid(reason: &str) -> Refusal {
    let reason = format!("Validation Failed: 1: {reason};");
    Refusal::new(400, Kind::Validation, reason)
}

/// The settings and mappings of the indices that pairs are kept in.
#[must_use]
pub fn index() -> Value {
    let keyword = json!({"type": "keyword"});
    json!({
        "settings": {"index": {"hidden": true, "number_of_shards": 1, "auto_expand_replicas": "0-1"}},
        "mappings": {"dynamic": false, "properties": {
            "finding1": keyword,
            "finding2": keyword,
            "timestamp": {"type": "date"},
        }},
    })
}

#[cfg(test)]
mod tests;
