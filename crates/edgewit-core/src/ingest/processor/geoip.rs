//! `geoip`: where an IP address is, or whose network it belongs to, from a `MaxMind` database.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/geoip/>

use std::net::{IpAddr, Ipv6Addr};

use serde_json::{Map, Value};

use super::{Env, Flow, Step};
use crate::{
    error::IndexError,
    ingest::{
        config::Config,
        document::Document,
        geo::{Database, Databases},
    },
};

#[derive(Debug)]
struct GeoIp {
    field: String,
    target: String,
    database: Database,
    /// In lower case.
    properties: Vec<String>,
    ignore_missing: bool,
    first_only: bool,
}

/// Parses `geoip`: `field`, `target_field`, `database_file`, `properties`, `ignore_missing`, `first_only`.
///
/// # Errors
///
/// OpenSearch's `parse_exception` for missing or wrong options, a database that is not in `databases`, and a property
/// it does not have.
pub fn parse(config: &mut Config, databases: &Databases) -> Result<Box<dyn Step>, IndexError> {
    let field = config.string("field")?;
    let target = config
        .opt_string("target_field")?
        .unwrap_or_else(|| "geoip".to_owned());
    let file = config
        .opt_string("database_file")?
        .unwrap_or_else(|| "GeoLite2-City.mmdb".to_owned());
    let properties = config.opt_list("properties")?;
    let ignore_missing = config.boolean("ignore_missing", false)?;
    let first_only = config.boolean("first_only", true)?;
    let database = databases
        .open(&file)
        .map_err(|err| {
            config.error(
                Some("database_file"),
                format!("[database_file] {}", err.reason),
            )
        })?
        .ok_or_else(|| {
            config.error(
                Some("database_file"),
                format!("[database_file] database file [{file}] doesn't exist"),
            )
        })?;
    let known = database.kind().properties();
    for property in properties.iter().flatten() {
        if !known.contains(&property.to_uppercase().as_str()) {
            return Err(config.error(
                Some("properties"),
                format!(
                    "[properties] illegal property value [{property}]. valid values are [{}]",
                    known.join(", ")
                ),
            ));
        }
    }
    let defaults = || database.kind().defaults().iter().map(ToString::to_string);
    let properties = properties
        .unwrap_or_else(|| defaults().collect())
        .iter()
        .map(|name| name.to_lowercase())
        .collect();
    Ok(Box::new(GeoIp {
        field,
        target,
        database,
        properties,
        ignore_missing,
        first_only,
    }))
}

impl GeoIp {
    /// The chosen properties of the address `text`; `None` when nothing is known of it.
    fn about(&self, text: &str) -> Result<Option<Map<String, Value>>, IndexError> {
        let address = address(text)?;
        let Some(mut fields) = self.database.lookup(address)? else {
            return Ok(None);
        };
        fields.retain(|name, _| self.properties.iter().any(|property| property == name));
        Ok((!fields.is_empty()).then_some(fields))
    }

    /// What is known of each of `items`, the first of them alone if `first_only`.
    fn about_each(&self, items: &[Value]) -> Result<Option<Value>, IndexError> {
        let mut found = Vec::new();
        for item in items {
            let Value::String(text) = item else {
                return Err(IndexError::illegal_argument(format!(
                    "array in field [{}] should only contain strings",
                    self.field
                )));
            };
            let fields = self.about(text)?.map(Value::Object);
            if self.first_only && fields.is_some() {
                return Ok(fields);
            }
            found.push(fields);
        }
        Ok(found
            .iter()
            .any(Option::is_some)
            .then(|| found.into_iter().map(Option::unwrap_or_default).collect()))
    }
}

/// The address that `text` is.
///
/// # Errors
///
/// It is none.
pub(super) fn address(text: &str) -> Result<IpAddr, IndexError> {
    let wrong = || format!("'{text}' is not an IP string literal.");
    parsed(text).ok_or_else(|| IndexError::illegal_argument(wrong()))
}

/// The address that `text` is, `None` for anything else. An IPv4 address mapped into IPv6 is an IPv4 one, which has no
/// zone; that of an IPv6 address, after `%`, is left out.
fn parsed(text: &str) -> Option<IpAddr> {
    let Some((address, zone)) = text.split_once('%') else {
        return text
            .parse()
            .ok()
            .map(|address: IpAddr| address.to_canonical());
    };
    let address: Ipv6Addr = address.parse().ok()?;
    (!zone.is_empty() && address.to_ipv4_mapped().is_none()).then_some(address.into())
}

impl Step for GeoIp {
    fn run(&self, doc: &mut Document, _env: &mut Env<'_>) -> Result<Flow, IndexError> {
        if !self.ignore_missing && doc.get(&self.field) == Ok(&Value::Null) {
            return Err(IndexError::illegal_argument(format!(
                "field [{}] is null, cannot extract geoip information.",
                self.field
            )));
        }
        let found = match doc.get_present(&self.field, self.ignore_missing)? {
            None => None,
            Some(Value::String(text)) => self.about(text)?.map(Value::Object),
            Some(Value::Array(items)) => self.about_each(items)?,
            Some(_) => {
                return Err(IndexError::illegal_argument(format!(
                    "field [{}] should contain only string or array of strings",
                    self.field
                )));
            }
        };
        if let Some(found) = found {
            doc.set(&self.target, found)?;
        }
        Ok(Flow::Continue)
    }
}

#[cfg(test)]
mod tests;
