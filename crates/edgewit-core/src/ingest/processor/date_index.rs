//! `date_index_name`: points a document at an index named after a date in it, rounded by `date_rounding`, by
//! writing a date math name (`<prefix{date||/M{format|zone}}>`) to `_index`, which the write then resolves.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/date-index-name/>

use serde_json::Value;

use super::{
    Env, Flow, Step,
    date::{Format, formats, read},
};
use crate::{
    aggs::zone::Zone,
    date_format, date_render,
    error::{ErrorKind, IndexError},
    ingest::{config::Config, document::Document, java, mustache::Template},
    java_time::language_tag,
};

const DEFAULT_FORMAT: &str = "yyyy-MM-dd'T'HH:mm:ss.SSSXX";

#[derive(Debug)]
struct DateIndexName {
    field: String,
    prefix: Option<Template>,
    rounding: Template,
    format: Option<Template>,
    formats: Vec<Format>,
    /// As [`crate::java_time::tag`] shows it.
    locale: String,
    /// `None` when the processor names none.
    zone: Option<Zone>,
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
    let zone_id = config.opt_string("timezone")?;
    let zone = match &zone_id {
        None => None,
        Some(id) => Some(Zone::parse(id).ok_or_else(|| {
            config.wrap(IndexError::of(
                ErrorKind::Exception,
                format!("java.time.zone.ZoneRulesException: Unknown time-zone ID: {id}"),
            ))
        })?),
    };
    let locale = match config.opt_string("locale")? {
        None => "en".to_owned(),
        Some(given) => language_tag(&given).ok_or_else(|| {
            config.wrap(IndexError::of(
                ErrorKind::Exception,
                format!(
                    "java.lang.IllegalArgumentException: Invalid language tag specified: {given}"
                ),
            ))
        })?,
    };
    Ok(Box::new(DateIndexName {
        field,
        prefix,
        rounding,
        format,
        formats,
        locale,
        zone_id: zone_id
            .filter(|_| zone.as_ref().is_some_and(|zone| zone.fixed() != Some(0)))
            .unwrap_or_else(|| "UTC".to_owned()),
        zone,
    }))
}

impl Step for DateIndexName {
    fn run(&self, doc: &mut Document, _env: &mut Env<'_>) -> Result<Flow, IndexError> {
        let text = java::to_string(doc.get(&self.field)?);
        let (moment, offset) = read(&self.formats, &text, self.zone.as_ref(), &self.locale)
            .ok_or_else(|| {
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
        date_format::check(&format).map_err(|_| {
            IndexError::illegal_argument(format!(
                "the date pattern [{format}] is not supported by Edgewit"
            ))
        })?;
        let date = date_render::render_moment(&format, moment, &Zone::Fixed(offset));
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
