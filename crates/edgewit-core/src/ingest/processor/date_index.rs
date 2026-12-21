//! `date_index_name`: points a document at an index named after a date in it, rounded by `date_rounding`, by
//! writing a date math name (`<prefix{date||/M{format|zone}}>`) to `_index`, which the write then resolves.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/date-index-name/>

use serde_json::Value;

use super::{
    Env, Flow, Step,
    date::{Format, formats, zoned},
};
use crate::{
    aggs::zone::Zone,
    error::{ErrorKind, IndexError},
    ingest::{config::Config, document::Document, java, mustache::Template},
    java_time::Pattern,
};

const DEFAULT_FORMAT: &str = "yyyy-MM-dd'T'HH:mm:ss.SSSXX";

#[derive(Debug)]
struct DateIndexName {
    field: String,
    prefix: Option<Template>,
    rounding: Template,
    format: Option<Template>,
    formats: Vec<Format>,
    zone: Zone,
    zone_id: String,
}

/// Parses `date_index_name`: `field`, `date_rounding`, `index_name_prefix`, `index_name_format`, `date_formats`,
/// `timezone`, `locale`.
///
/// # Errors
///
/// OpenSearch's `parse_exception` for missing options, its `exception` for an unknown time zone, and a 400 for a
/// date pattern Edgewit does not read.
pub fn parse(config: &mut Config) -> Result<Box<dyn Step>, IndexError> {
    let field = config.string("field")?;
    let prefix = config.opt_template("index_name_prefix")?;
    let rounding = config.template("date_rounding")?;
    let format = config.opt_template("index_name_format")?;
    let names = match config.opt_list("date_formats")? {
        Some(names) => names.into_iter().map(Value::String).collect(),
        None => vec![Value::from(DEFAULT_FORMAT)],
    };
    let formats = formats(config, "date_formats", &names)?;
    let zone_id = config
        .opt_string("timezone")?
        .unwrap_or_else(|| "UTC".to_owned());
    let Some(zone) = Zone::parse(&zone_id) else {
        return Err(config.wrap(IndexError::of(
            ErrorKind::Exception,
            format!("java.time.zone.ZoneRulesException: Unknown time-zone ID: {zone_id}"),
        )));
    };
    // Names of months and days are written in English, whatever the `locale`.
    config.opt_string("locale")?;
    Ok(Box::new(DateIndexName {
        field,
        prefix,
        rounding,
        format,
        formats,
        zone_id: if zone.fixed() == Some(0) {
            "UTC".to_owned()
        } else {
            zone_id
        },
        zone,
    }))
}

impl Step for DateIndexName {
    fn run(&self, doc: &mut Document, _env: &mut Env<'_>) -> Result<Flow, IndexError> {
        let text = java::to_string(doc.get(&self.field)?);
        let (millis, offset) = zoned(&self.formats, &text, &self.zone).ok_or_else(|| {
            IndexError::illegal_argument(format!("unable to parse date [{text}]"))
        })?;
        let prefix = self
            .prefix
            .as_ref()
            .map(|prefix| prefix.render(doc))
            .unwrap_or_default();
        let rounding = self.rounding.render(doc);
        let format = self
            .format
            .as_ref()
            .map_or_else(|| "yyyy-MM-dd".to_owned(), |format| format.render(doc));
        let pattern = Pattern::new(&format).ok_or_else(|| {
            IndexError::illegal_argument(format!(
                "the date pattern [{format}] is not supported by Edgewit"
            ))
        })?;
        let date = pattern.format(millis, offset);
        let name = format!(
            "<{prefix}{{{date}||/{rounding}{{{format}|{}}}}}>",
            self.zone_id
        );
        doc.set("_index", Value::String(name))?;
        Ok(Flow::Continue)
    }
}

#[cfg(test)]
mod tests;
