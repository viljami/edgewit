//! The processors that give a document its `_routing` from what it says, so that documents that are read together are on
//! one shard: `hierarchical_routing`, `acl_routing` and `temporal_routing`.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/hierarchical-routing/>
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/acl-routing/>
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/temporal-routing/>

use serde_json::Value;

use super::{Env, Flow, Step};
use crate::{
    error::IndexError,
    ingest::{
        config::Config,
        document::Document,
        java,
        routing::{Paths, Times, of_acl},
    },
};

const ROUTING: &str = "_routing";

/// What every one of them has: the field that it reads, and when it leaves a document as it is.
const FLAGS: [(&str, bool); 2] = [("ignore_missing", false), ("override_existing", true)];

/// What the value of a field is made into.
#[derive(Debug)]
enum Kind {
    Path(Paths),
    Acl { target: String },
    Time(Times),
}

#[derive(Debug)]
struct Routing {
    field: String,
    ignore_missing: bool,
    replaces: bool,
    kind: Kind,
}

/// Parses `hierarchical_routing`: `path_field`, `anchor_depth`, `path_separator`, `ignore_missing`, `override_existing`.
///
/// # Errors
///
/// OpenSearch's `parse_exception` for an option that is missing or not possible.
pub fn hierarchical(config: &mut Config) -> Result<Box<dyn Step>, IndexError> {
    let (field, flags, paths) = Paths::parse(config, FLAGS)?;
    Ok(step(field, flags, Kind::Path(paths)))
}

/// Parses `temporal_routing`: `timestamp_field`, `granularity`, `format`, `ignore_missing`, `override_existing`,
/// `hash_bucket`.
///
/// # Errors
///
/// OpenSearch's `parse_exception` for an option that is missing or not possible.
pub fn temporal(config: &mut Config) -> Result<Box<dyn Step>, IndexError> {
    let (field, flags, times) = Times::parse(config, FLAGS)?;
    Ok(step(field, flags, Kind::Time(times)))
}

/// Parses `acl_routing`: `acl_field`, `target_field`, `ignore_missing`, `override_existing`.
///
/// # Errors
///
/// OpenSearch's `parse_exception` for an option that is missing or not possible.
pub fn acl(config: &mut Config) -> Result<Box<dyn Step>, IndexError> {
    let field = config.string("acl_field")?;
    let target = config.opt_string("target_field")?;
    let target = target.unwrap_or_else(|| ROUTING.to_owned());
    let mut flags = [false; 2];
    for (slot, (name, default)) in flags.iter_mut().zip(FLAGS) {
        *slot = config.boolean(name, default)?;
    }
    Ok(step(field, flags, Kind::Acl { target }))
}

fn step(field: String, [ignore_missing, replaces]: [bool; 2], kind: Kind) -> Box<dyn Step> {
    Box::new(Routing {
        field,
        ignore_missing,
        replaces,
        kind,
    })
}

impl Routing {
    /// The text of its field; `None` when it is not there and need not be.
    fn text(&self, doc: &Document) -> Result<Option<String>, IndexError> {
        let field = &self.field;
        let why = match doc.get(field) {
            Err(_) | Ok(Value::Null) if self.ignore_missing => return Ok(None),
            Err(error) => return Err(error),
            Ok(Value::Null) if matches!(self.kind, Kind::Path(_)) => "doesn't exist".to_owned(),
            Ok(Value::Null) => format!("not present as part of path [{field}]"),
            Ok(Value::String(text)) if text.is_empty() && matches!(self.kind, Kind::Path(_)) => {
                if self.ignore_missing {
                    return Ok(None);
                }
                "is null or empty".to_owned()
            }
            Ok(value) => return Ok(Some(java::to_string(value))),
        };
        let why = format!("field [{field}] {why}");
        Err(IndexError::illegal_argument(why))
    }
}

impl Step for Routing {
    fn run(&self, doc: &mut Document, _env: &mut Env<'_>) -> Result<Flow, IndexError> {
        let has = |field| doc.get(field).is_ok_and(|value| !value.is_null());
        let is_acl = matches!(self.kind, Kind::Acl { .. });
        // That of an access list reads its field first, and fails without it.
        if !self.replaces && !is_acl && has(ROUTING) {
            return Ok(Flow::Continue);
        }
        let Some(text) = self.text(doc)? else {
            return Ok(Flow::Continue);
        };
        let (target, routing) = match &self.kind {
            Kind::Path(paths) => (ROUTING, paths.routing(&text)),
            Kind::Time(times) => (ROUTING, times.routing(&text)?),
            Kind::Acl { target } if !self.replaces && doc.has(target) => {
                return Ok(Flow::Continue);
            }
            Kind::Acl { target } => (target.as_str(), of_acl(&text)),
        };
        doc.set(target, routing.into())?;
        Ok(Flow::Continue)
    }
}
