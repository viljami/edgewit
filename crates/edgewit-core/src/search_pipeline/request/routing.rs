//! The processors that search only the shards where the matching documents are, by the routing that the ingest processors
//! of the same name gave them: `hierarchical_routing_search`, `acl_routing_search` and `temporal_routing_search`.

use serde_json::{Map, Value};

use super::{State, Step, visit::visit};
use crate::{
    error::IndexError,
    ingest::{
        config::Config,
        java,
        routing::{Paths, Times, of_acl},
    },
};

/// `enable_auto_detection` changes nothing, as in OpenSearch.
const FLAGS: [(&str, bool); 1] = [("enable_auto_detection", true)];

#[derive(Debug)]
enum Kind {
    Path(Paths),
    /// `extract_from_query`: without it the processor does nothing.
    Acl {
        extracts: bool,
    },
    Time(Times),
}

#[derive(Debug)]
struct Routing {
    field: String,
    kind: Kind,
}

/// The step of the processor type `config.kind()`; `None` when it is none of these.
pub(super) fn parse(config: &mut Config) -> Result<Option<Box<dyn Step>>, IndexError> {
    let (field, kind) = match config.kind() {
        "hierarchical_routing_search" => {
            let (field, _, paths) = Paths::parse(config, FLAGS)?;
            (field, Kind::Path(paths))
        }
        "acl_routing_search" => {
            let field = config.string("acl_field")?;
            let extracts = config.boolean("extract_from_query", true)?;
            (field, Kind::Acl { extracts })
        }
        "temporal_routing_search" => {
            let (field, _, times) = Times::parse(config, FLAGS)?;
            (field, Kind::Time(times))
        }
        _ => return Ok(None),
    };
    Ok(Some(Box::new(Routing { field, kind })))
}

impl Step for Routing {
    fn run(&self, body: &mut Map<String, Value>, state: &mut State) -> Result<(), IndexError> {
        let is_acl = matches!(self.kind, Kind::Acl { .. });
        let has = state.routing.as_ref().is_some_and(|own| !own.is_empty());
        if has && !is_acl || matches!(self.kind, Kind::Acl { extracts: false }) {
            return Ok(());
        }
        let Some(query) = body.get("query") else {
            return Ok(());
        };
        let mut routings = Vec::new();
        visit(query, is_acl, &mut |kind, options| {
            let Some(asked) = options.get(&self.field) else {
                return;
            };
            routings.extend(self.of(kind, asked));
        });
        routings.sort_unstable();
        routings.dedup();
        if !routings.is_empty() {
            state.routing = Some(routings.join(","));
        }
        Ok(())
    }
}

impl Routing {
    /// The routings of what a query of the type `kind` asks of the field.
    fn of(&self, kind: &str, asked: &Value) -> Vec<String> {
        match &self.kind {
            Kind::Acl { .. } => named(kind, asked).iter().map(|text| of_acl(text)).collect(),
            Kind::Path(paths) => {
                let mut starts = match kind {
                    "prefix" => value(asked, &["value"]),
                    "wildcard" => value(asked, &["value", "wildcard"]),
                    _ => named(kind, asked),
                };
                if kind == "wildcard" {
                    for start in &mut starts {
                        start.truncate(start.find(['*', '?']).unwrap_or(start.len()));
                    }
                }
                starts.retain(|start| !start.is_empty());
                starts.iter().map(|start| paths.routing(start)).collect()
            }
            // Only a `range` has ends.
            Kind::Time(times) => {
                let end = |names: [&str; 3]| {
                    let given = names.iter().find_map(|name| asked.get(name));
                    given.filter(|end| !end.is_null()).map(java::to_string)
                };
                let (from, to) = (end(["gte", "gt", "from"]), end(["lte", "lt", "to"]));
                // As in OpenSearch, a time that the format does not read, such as `now-1d`, leaves the search to all shards.
                times
                    .between(from.as_deref(), to.as_deref())
                    .unwrap_or_default()
            }
        }
    }
}

/// The values that a `term` or `terms` query of the type `kind` looks for.
fn named(kind: &str, asked: &Value) -> Vec<String> {
    match (kind, asked) {
        ("term", _) => value(asked, &["value"]),
        ("terms", Value::Array(values)) => values.iter().map(java::to_string).collect(),
        _ => Vec::new(),
    }
}

/// The value of a query on one field: `{"field": value}` or `{"field": {"value": value}}`.
fn value(asked: &Value, names: &[&str]) -> Vec<String> {
    match asked {
        Value::Object(options) => {
            let given = names.iter().filter_map(|name| options.get(*name));
            given.map(java::to_string).collect()
        }
        value => vec![java::to_string(value)],
    }
}
