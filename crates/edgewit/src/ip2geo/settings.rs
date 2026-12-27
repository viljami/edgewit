//! The cluster settings of datasources (`plugins.geospatial.ip2geo.*`), with OpenSearch's names and defaults.

use std::time::Duration;

use edgewit_core::{ip, units};
use serde_json::Value;

use crate::{cluster_settings::Store, error::OpenSearchError, ml::settings::listed};

/// Where the manifest of a datasource is that names none, and how often it is read again.
pub const ENDPOINT: &str = "plugins.geospatial.ip2geo.datasource.endpoint";
pub const DEFAULT_ENDPOINT: &str =
    "https://geoip.maps.opensearch.org/v1/geolite2-city/manifest.json";
pub const INTERVAL: &str = "plugins.geospatial.ip2geo.datasource.update_interval_in_days";

/// How many lines of a database are written at once.
pub const BATCH: &str = "plugins.geospatial.ip2geo.datasource.batch_size";

/// How long a server has for an answer.
pub const TIMEOUT: &str = "plugins.geospatial.ip2geo.timeout";

/// How many places OpenSearch keeps in memory. It means nothing here, where the index is fast enough.
pub const CACHE: &str = "plugins.geospatial.ip2geo.processor.cache_size";

/// The networks that no endpoint may be in: those of the machine and around it, which could tell more than a database.
pub const DENIED: &str = "plugins.geospatial.ip2geo.datasource.endpoint.denylist";
pub const DEFAULT_DENIED: &str = r#"[
"127.0.0.0/8", "169.254.0.0/16", "10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16", "0.0.0.0/8", "100.64.0.0/10",
"192.0.0.0/24", "192.0.2.0/24", "198.18.0.0/15", "192.88.99.0/24", "198.51.100.0/24", "203.0.113.0/24", "224.0.0.0/4",
"240.0.0.0/4", "255.255.255.255/32", "::1/128", "fe80::/10", "fc00::/7", "::/128", "2001:db8::/32", "ff00::/8"
]"#;

/// `value` of the setting `name` as it is kept: a list of networks and addresses.
///
/// # Errors
///
/// One of them cannot be read, so it would deny nothing.
pub fn check(name: &str, value: &Value) -> Result<Value, OpenSearchError> {
    let entries = listed(value);
    let wrong = entries
        .iter()
        .find(|entry| ip::cidr(entry).is_none() && ip::encode(entry).is_none());
    match wrong {
        Some(entry) => Err(OpenSearchError::illegal_argument(format!(
            "Failed to parse value [{entry}] for setting [{name}]: it is no network"
        ))),
        None => Ok(entries.into()),
    }
}

/// The networks of [`DENIED`] in effect.
pub(super) fn denied(settings: &Store) -> Vec<String> {
    let value = settings.value(DENIED);
    serde_json::from_str(&value).unwrap_or_else(|_| listed(&Value::String(value)))
}

/// The time of [`TIMEOUT`] in effect.
pub(super) fn patience(settings: &Store) -> Duration {
    let time = units::time_ms(&settings.value(TIMEOUT));
    time.map_or(Duration::from_secs(30), Duration::from_millis)
}

/// The whole number that the setting `name` has.
pub(super) fn number(settings: &Store, name: &str) -> i64 {
    settings.value(name).parse().unwrap_or(1)
}

#[cfg(test)]
mod tests;
