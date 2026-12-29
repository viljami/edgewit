//! A monitor: what is looked at, how often, and what for.

use serde_json::{Map, Value, json};

use crate::{
    Refusal,
    documents::Documents,
    fields::{Fields, flag, list, object, text},
    ppl,
    schedule::Schedule,
    template::{LONGEST, Template},
    trigger::{Trigger, When},
};

#[derive(Debug, Clone, PartialEq)]
pub struct Monitor {
    pub name: String,
    pub kind: Kind,
    /// When it was turned on, in milliseconds since 1970; `None` while it is off.
    pub enabled: Option<i64>,
    pub schedule: Schedule,
    pub input: Option<Input>,
    pub triggers: Vec<Trigger>,
    /// When it was last changed.
    pub updated: i64,
    /// What OpenSearch Dashboards keeps with a monitor.
    metadata: Option<Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Query,
    Bucket,
    Cluster,
    Document,
    Ppl,
}

const KINDS: &[(&str, Kind)] = &[
    ("query_level_monitor", Kind::Query),
    ("bucket_level_monitor", Kind::Bucket),
    ("cluster_metrics_monitor", Kind::Cluster),
    ("doc_level_monitor", Kind::Document),
    ("ppl_monitor", Kind::Ppl),
];

/// The APIs that a cluster metrics monitor can look at.
const APIS: &[(&str, &str)] = &[
    ("CLUSTER_HEALTH", "_cluster/health"),
    ("CLUSTER_STATS", "_cluster/stats"),
    ("CLUSTER_SETTINGS", "_cluster/settings"),
    ("NODES_STATS", "_nodes/stats"),
];

#[derive(Debug, Clone, PartialEq)]
pub enum Input {
    Search {
        indices: Vec<String>,
        /// The body of the search, a template over `period_start` and `period_end`.
        query: Value,
        template: Template,
    },
    Api {
        name: &'static str,
        path: &'static str,
    },
    Documents(Documents),
    /// A query, whose rows are looked at.
    Ppl {
        query: String,
    },
}

impl Kind {
    #[must_use]
    pub fn name(self) -> &'static str {
        let found = KINDS.iter().find(|(_, kind)| *kind == self);
        found.map_or("", |(name, _)| name)
    }
}

impl Monitor {
    /// The monitor in a request, at the time `now`. `make_id` gives an id to triggers and actions without one.
    ///
    /// # Errors
    ///
    /// A field is missing or cannot be used, or it needs something that Edgewit does not have.
    pub fn parse(
        body: &Value,
        now: i64,
        make_id: &mut dyn FnMut() -> String,
    ) -> Result<Self, Refusal> {
        let fields = object(body, "monitor")?;
        let name = text(fields, "name")?.ok_or_else(|| Refusal::bad("Monitor name is null"))?;
        let kind = kind(fields)?;
        let schedule = Schedule::parse(fields.get("schedule"))?;
        let triggers = list(fields, "triggers")?;
        let triggers = triggers
            .iter()
            .map(|trigger| Trigger::parse(trigger, make_id))
            .collect::<Result<Vec<_>, _>>()?;
        let fits = |trigger: &Trigger| match trigger.when {
            When::Results { .. } => matches!(kind, Kind::Query | Kind::Cluster),
            When::Buckets(_) => kind == Kind::Bucket,
            When::Documents { .. } => kind == Kind::Document,
            When::Monitors { .. } => false,
            When::Ppl(_) => kind == Kind::Ppl,
        };
        if let Some(trigger) = triggers.iter().find(|trigger| !fits(trigger)) {
            return Err(Refusal::bad(format!(
                "Incompatible trigger [{}] for monitor type [{}]",
                trigger.id,
                kind.name()
            )));
        }
        let mut ids: Vec<&str> = triggers.iter().map(|trigger| trigger.id.as_str()).collect();
        ids.sort_unstable();
        let mut pairs = ids.iter().zip(ids.iter().skip(1));
        if let Some((id, _)) = pairs.find(|(id, next)| id == next) {
            return Err(Refusal::bad(format!(
                "Duplicate trigger id: {id}. Trigger ids must be unique."
            )));
        }
        if kind == Kind::Ppl && triggers.is_empty() {
            return Err(Refusal::bad("PPL Monitor must include at least 1 trigger."));
        }
        Ok(Self {
            name,
            kind,
            enabled: flag(fields, "enabled")?.unwrap_or(true).then_some(now),
            schedule,
            input: input(fields, kind, make_id)?,
            triggers,
            updated: now,
            metadata: fields
                .get("ui_metadata")
                .filter(|value| value.is_object())
                .cloned(),
        })
    }

    /// The monitor that [`Self::render`] wrote.
    ///
    /// # Errors
    ///
    /// Those of [`Self::parse`].
    pub fn read(rendered: &Value) -> Result<Self, Refusal> {
        let updated = rendered["last_update_time"].as_i64().unwrap_or(0);
        let mut monitor = Self::parse(rendered, updated, &mut String::new)?;
        monitor.enabled = rendered["enabled_time"].as_i64();
        Ok(monitor)
    }

    /// Takes the time it was turned on from the monitor it replaces, when both are on.
    #[must_use]
    pub fn replacing(mut self, before: &Self) -> Self {
        self.enabled = self.enabled.map(|now| before.enabled.unwrap_or(now));
        self
    }

    /// The monitor as the API shows it.
    #[must_use]
    pub fn render(&self) -> Value {
        let inputs: Vec<Value> = self.input.iter().map(Input::render).collect();
        let triggers: Vec<Value> = self.triggers.iter().map(Trigger::render).collect();
        let mut monitor = json!({
            "type": "monitor",
            "schema_version": 9,
            "name": self.name,
            "monitor_type": self.kind.name(),
            "enabled": self.enabled.is_some(),
            "enabled_time": self.enabled,
            "schedule": self.schedule.render(),
            "inputs": inputs,
            "triggers": triggers,
            "last_update_time": self.updated,
            "owner": "alerting",
        });
        if let Some(metadata) = &self.metadata {
            monitor["ui_metadata"] = metadata.clone();
        }
        monitor
    }

    /// The indices that it looks at.
    #[must_use]
    pub fn indices(&self) -> &[String] {
        self.input.as_ref().map_or(&[], Input::indices)
    }

    /// The aggregations whose buckets its triggers look at.
    pub fn parents(&self) -> impl Iterator<Item = &str> {
        let mut parents: Vec<&str> = self
            .triggers
            .iter()
            .filter_map(|trigger| match &trigger.when {
                When::Buckets(selector) => Some(selector.parent.as_str()),
                When::Results { .. }
                | When::Documents { .. }
                | When::Monitors { .. }
                | When::Ppl(_) => None,
            })
            .collect();
        parents.sort_unstable();
        parents.dedup();
        parents.into_iter()
    }

    /// Whether a message shows documents: `ctx.alerts.sample_documents`.
    #[must_use]
    pub fn shows_documents(&self) -> bool {
        let shows = |template: &Template| template.source.contains("sample_documents");
        let mut actions = self.triggers.iter().flat_map(|trigger| &trigger.actions);
        actions.any(|action| shows(&action.message) || action.subject.as_ref().is_some_and(shows))
    }

    /// What messages can say about the monitor: `ctx.monitor`.
    #[must_use]
    pub fn model(&self, id: &str, version: u64) -> Value {
        let mut monitor = self.render();
        if let Some(fields) = monitor.as_object_mut() {
            for name in ["type", "schema_version", "triggers", "owner", "ui_metadata"] {
                fields.remove(name);
            }
        }
        monitor["_id"] = json!(id);
        monitor["_version"] = json!(version);
        monitor
    }
}

fn kind(fields: &Fields) -> Result<Kind, Refusal> {
    let Some(name) = text(fields, "monitor_type")? else {
        return Ok(Kind::Query);
    };
    let found = KINDS.iter().find(|(known, _)| *known == name);
    found.map(|(_, kind)| *kind).ok_or_else(|| {
        let known: Vec<&str> = KINDS.iter().map(|(name, _)| *name).collect();
        Refusal::bad(format!(
            "Monitor type [{name}] is not supported by Edgewit: use {}",
            known.join(", ")
        ))
    })
}

fn input(
    fields: &Fields,
    kind: Kind,
    make_id: &mut dyn FnMut() -> String,
) -> Result<Option<Input>, Refusal> {
    let inputs = list(fields, "inputs")?;
    if inputs.len() > 1 {
        return Err(Refusal::bad("Monitors can only have 1 search input."));
    }
    if kind == Kind::Ppl {
        return ppl::input(fields).map(Some);
    }
    if kind == Kind::Document {
        let input = inputs
            .first()
            .and_then(|input| input.get("doc_level_input"));
        let input = input
            .ok_or_else(|| Refusal::bad("A doc_level_monitor needs a [doc_level_input] input"))?;
        let input = Documents::parse(object(input, "doc_level_input")?, make_id)?;
        return Ok(Some(Input::Documents(input)));
    }
    let Some(input) = inputs.first() else {
        return Ok(None);
    };
    let input = object(input, "input")?;
    match (input.get("search"), input.get("uri")) {
        (Some(_), _) if kind == Kind::Cluster => Err(Refusal::bad(
            "A cluster_metrics_monitor needs a [uri] input",
        )),
        (Some(search), _) => search_of(object(search, "search")?).map(Some),
        (None, Some(_)) if kind == Kind::Bucket => Err(Refusal::bad(
            "A bucket_level_monitor needs a [search] input",
        )),
        (None, Some(uri)) => api_of(object(uri, "uri")?).map(Some),
        (None, None) => Err(Refusal::bad(
            "This input is not supported by Edgewit: use [search] or [uri]",
        )),
    }
}

fn search_of(search: &Fields) -> Result<Input, Refusal> {
    let indices = list(search, "indices")?.iter().map(|index| {
        let index = index.as_str().filter(|index| !index.is_empty());
        index
            .map(str::to_owned)
            .ok_or_else(|| Refusal::bad("[indices] must be a list of names"))
    });
    let indices = indices.collect::<Result<Vec<_>, _>>()?;
    if indices.is_empty() {
        return Err(Refusal::bad("[indices] of a search input is missing"));
    }
    let query = search
        .get("query")
        .cloned()
        .unwrap_or_else(|| Value::Object(Map::new()));
    object(&query, "query")?;
    Ok(Input::Search {
        indices,
        template: Template::parse(&query.to_string())?,
        query,
    })
}

fn api_of(uri: &Fields) -> Result<Input, Refusal> {
    let kind = text(uri, "api_type")?.unwrap_or_default();
    let mut path = text(uri, "path")?.unwrap_or_default();
    if path.is_empty() {
        let url = text(uri, "url")?.unwrap_or_default();
        let after = url.split_once("://").map_or(url.as_str(), |(_, rest)| rest);
        path = after
            .split_once('/')
            .map(|(_, path)| path.to_owned())
            .unwrap_or_default();
    }
    if text(uri, "path_params")?.is_some_and(|params| !params.is_empty()) {
        return Err(Refusal::bad(
            "[path_params] of a uri input is not supported by Edgewit",
        ));
    }
    let path = path.trim_matches('/');
    let found = APIS
        .iter()
        .find(|(name, known)| *known == path || path.is_empty() && *name == kind);
    found
        .map(|(name, path)| Input::Api { name, path })
        .ok_or_else(|| {
            let known: Vec<&str> = APIS.iter().map(|(_, path)| *path).collect();
            Refusal::bad(format!(
                "A monitor cannot look at [{path}] in Edgewit: use {}",
                known.join(", ")
            ))
        })
}

impl Input {
    /// The indices that it looks at.
    #[must_use]
    pub fn indices(&self) -> &[String] {
        match self {
            Self::Search { indices, .. } => indices,
            Self::Documents(input) => &input.indices,
            Self::Api { .. } | Self::Ppl { .. } => &[],
        }
    }

    fn render(&self) -> Value {
        match self {
            Self::Search { indices, query, .. } => {
                json!({"search": {"indices": indices, "query": query}})
            }
            Self::Api { name, path } => json!({"uri": {
                "api_type": name,
                "path": path,
                "path_params": "",
                "url": format!("http://localhost:9200/{path}"),
                "clusters": [],
            }}),
            Self::Documents(input) => input.render(),
            Self::Ppl { query } => {
                json!({ppl::INPUT: {"query": query, "query_language": "ppl"}})
            }
        }
    }
}

/// The body of a search for the time from `start` to `end`.
///
/// # Errors
///
/// The template makes no JSON.
pub fn body(template: &Template, start: i64, end: i64) -> Result<Value, String> {
    let model = json!({"period_start": start, "period_end": end});
    let text = template.render(&model, LONGEST.max(2 * template.source.len()))?;
    serde_json::from_str(&text).map_err(|err| format!("the query is no JSON: {err}"))
}

#[cfg(test)]
mod tests;
