//! Reading a rollup job, with the messages of OpenSearch's index-management plugin.

use std::str;

use serde_json::Value;

use super::{Dimension, Job, MetricField, Schedule, invalid, target_settings};
use crate::{
    error::{ErrorKind, IndexError},
    json_tree::{self, Kind, Node},
    search::{
        given::{self, list, mistaken, object},
        params::text,
    },
};

/// The refusal of a field that no job has.
pub(super) fn unknown(name: &str) -> IndexError {
    invalid(format!("Invalid field [{name}] found in Rollup."))
}

impl Job {
    /// Parses a `PUT _plugins/_rollup/jobs/<id>` body for a job created at `now_ms`.
    ///
    /// # Errors
    ///
    /// `parse_exception` for an empty body, `json_parse_exception` for one that is no JSON, and what the
    /// index-management plugin refuses, with its messages.
    pub fn parse(id: &str, body: &[u8], now_ms: i64) -> Result<Self, IndexError> {
        if body.iter().all(u8::is_ascii_whitespace) {
            return Err(IndexError::parse("request body is required"));
        }
        let no_json = |why: String| IndexError::of(ErrorKind::JsonParseException, why);
        let body = str::from_utf8(body).map_err(|why| no_json(why.to_string()))?;
        let tree = json_tree::parse(body).map_err(no_json)?;
        // OpenSearch reads the first field, whatever its name.
        match object(&tree)?.first() {
            Some(rollup) => Self::read(id, &rollup.value, now_ms),
            None => Err(mistaken("FIELD_NAME", "END_OBJECT", tree.end)),
        }
    }

    /// Reads the object `node`, a job.
    ///
    /// # Errors
    ///
    /// Those of [`Job::parse`].
    pub fn read(id: &str, node: &Node, now_ms: i64) -> Result<Self, IndexError> {
        let mut given = Given::default();
        for field in object(node)? {
            given.take(&field.name, &field.value, now_ms)?;
        }
        given.job(id, now_ms)
    }
}

/// What a body has said so far.
#[derive(Default)]
struct Given {
    is_disabled: bool,
    continuous: bool,
    schedule: Option<Schedule>,
    enabled_time: Option<i64>,
    description: Option<String>,
    source_index: Option<String>,
    target_index: Option<String>,
    target_index_settings: Option<target_settings::Settings>,
    metadata_id: Option<String>,
    page_size: Option<i32>,
    delay: Option<i64>,
    dimensions: Vec<Dimension>,
    metrics: Vec<MetricField>,
    routing_field: Option<String>,
}

impl Given {
    fn take(&mut self, name: &str, value: &Node, now: i64) -> Result<(), IndexError> {
        let is_null = value.kind == Kind::Null;
        match name {
            "enabled" => self.is_disabled = !given::flag(value)?,
            "continuous" => self.continuous = given::flag(value)?,
            "schedule" => self.schedule = Some(Schedule::read(value, now)?),
            "enabled_time" => self.enabled_time = instant(value)?,
            // OpenSearch reads these and then sets them itself.
            "last_updated_time" => drop(instant(value)?),
            "schema_version" => drop(given::long(value)?),
            "rollup_id" => drop(text(value)?),
            "description" => self.description = Some(text(value)?),
            "source_index" => self.source_index = Some(text(value)?),
            "target_index" => self.target_index = Some(text(value)?),
            "target_index_settings" => {
                self.target_index_settings = Some(target_settings::read(value)?);
            }
            "metadata_id" if is_null => self.metadata_id = None,
            "metadata_id" => self.metadata_id = Some(text(value)?),
            "routing_field" if is_null => self.routing_field = None,
            "routing_field" => self.routing_field = Some(text(value)?),
            "page_size" => self.page_size = Some(given::int(value)?),
            "delay" if is_null => self.delay = None,
            "delay" => self.delay = Some(given::long(value)?),
            "dimensions" => {
                for dimension in list(value)? {
                    self.dimensions.push(Dimension::read(dimension)?);
                }
            }
            "metrics" => {
                for metric in list(value)? {
                    self.metrics.push(MetricField::read(metric)?);
                }
            }
            // Who made the job is known without them.
            "roles" => {
                for role in list(value)? {
                    text(role)?;
                }
            }
            "user" if is_null => {}
            "user" => drop(object(value)?),
            other => return Err(unknown(other)),
        }
        Ok(())
    }

    /// Refuses dimensions without exactly one date histogram, their first.
    fn job(self, id: &str, now: i64) -> Result<Job, IndexError> {
        let missing = |what: &str| invalid(format!("Rollup {what} is null"));
        let mut schedule = self.schedule.ok_or_else(|| missing("schedule"))?;
        let description = self.description.ok_or_else(|| missing("description"))?;
        let source_index = self.source_index.ok_or_else(|| missing("source index"))?;
        let target_index = self.target_index.ok_or_else(|| missing("target index"))?;
        let page_size = self.page_size.ok_or_else(|| missing("page size"))?;
        if source_index == target_index {
            return Err(invalid("Your source and target index cannot be the same"));
        }
        if let Some(settings) = &self.target_index_settings {
            target_settings::check(settings)?;
        }
        check_dimensions(&self.dimensions)?;
        let page_size = u64::try_from(page_size)
            .ok()
            .filter(|size| (1..=10_000).contains(size))
            .ok_or_else(|| invalid("Page size must be between 1 and 10,000"))?;
        if let Some(delay) = self.delay {
            if delay < 0 {
                return Err(invalid("Delay must be non-negative if set"));
            }
            if delay > now {
                return Err(invalid("Delay must be less than the current unix time"));
            }
        }
        check_routing(self.routing_field.as_deref(), &self.dimensions)?;
        if source_index.is_empty() {
            return Err(IndexError::not_found(""));
        }
        if target_index.contains(['*', '?']) {
            let why = format!("target_index value is invalid: {target_index}");
            return Err(IndexError::of(ErrorKind::RefusedStatusException, why));
        }
        if self.continuous {
            schedule.delayed(self.delay);
        }
        let enabled = !self.is_disabled;
        Ok(Job {
            id: id.to_owned(),
            enabled,
            schedule,
            last_updated_time: now,
            enabled_time: enabled.then(|| self.enabled_time.unwrap_or(now)),
            description,
            source_index,
            target_index,
            target_index_settings: self.target_index_settings,
            metadata_id: self.metadata_id,
            page_size,
            delay: self.delay,
            continuous: self.continuous,
            dimensions: self.dimensions,
            metrics: self.metrics,
            routing_field: self.routing_field,
            owners: None,
        })
    }
}

/// The parts that a rollup action of an ISM policy shares with a job, as they are shown: its dimensions, metrics,
/// routing and settings.
///
/// # Errors
///
/// Those of [`Job::parse`].
pub(crate) fn parts(node: &Node) -> Result<Vec<(&'static str, Value)>, IndexError> {
    let shared = [
        "dimensions",
        "metrics",
        "routing_field",
        "target_index_settings",
    ];
    let mut given = Given::default();
    for field in object(node)? {
        if shared.contains(&field.name.as_str()) {
            given.take(&field.name, &field.value, 0)?;
        }
    }
    check_dimensions(&given.dimensions)?;
    check_routing(given.routing_field.as_deref(), &given.dimensions)?;
    let dimensions = given.dimensions.iter().map(Dimension::render).collect();
    let metrics = given.metrics.iter().map(MetricField::render).collect();
    let mut parts = vec![("dimensions", dimensions), ("metrics", metrics)];
    if let Some(settings) = &given.target_index_settings {
        target_settings::check(settings)?;
        parts.push(("target_index_settings", target_settings::render(settings)));
    }
    Ok(parts)
}

/// A time in epoch milliseconds, or none.
fn instant(node: &Node) -> Result<Option<i64>, IndexError> {
    match node.kind {
        Kind::Null => Ok(None),
        Kind::Array(_) | Kind::Object(_) => {
            let why = format!(
                "Failed to parse object: unexpected token [{}] found",
                node.token()
            );
            Err(IndexError::parsing(why, node.pos))
        }
        _ => given::long(node).map(Some),
    }
}

fn check_dimensions(dimensions: &[Dimension]) -> Result<(), IndexError> {
    let is_date = |dimension: &Dimension| matches!(dimension, Dimension::DateHistogram { .. });
    if dimensions.iter().filter(|one| is_date(one)).count() != 1 {
        return Err(invalid(
            "Must specify precisely one date histogram dimension",
        ));
    }
    if !dimensions.first().is_some_and(is_date) {
        return Err(invalid("The first dimension must be a date histogram"));
    }
    Ok(())
}

fn check_routing(field: Option<&str>, dimensions: &[Dimension]) -> Result<(), IndexError> {
    let routes = |dimension: &Dimension| matches!(dimension, Dimension::Terms { source_field, .. } if Some(source_field.as_str()) == field);
    match field {
        Some(field) if !dimensions.iter().any(routes) => Err(invalid(format!(
            "Routing field [{field}] must match a terms dimension"
        ))),
        _ => Ok(()),
    }
}
