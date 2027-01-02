//! How a server is signed in to.

use std::collections::BTreeMap;

use super::{LONGEST, Source};
use crate::Fault;

/// A part of a Prometheus server, each of which can be somewhere else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Queries,
    /// What has the rules, and the same login as the queries.
    Ruler,
    Alertmanager,
}

/// What a request shows to a server.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Login<'a> {
    Basic {
        name: &'a str,
        password: &'a str,
    },
    /// A signature of AWS, for its managed Prometheus.
    Aws {
        region: &'a str,
        access_key: &'a str,
        secret_key: &'a str,
    },
}

/// The ways to sign in, each with what it needs in the order in which OpenSearch lists it.
const BASIC: [&str; 2] = ["password", "username"];
const AWS: [&str; 3] = ["secret_key", "access_key", "region"];

impl Source {
    /// How requests to `part` are signed in; `None` for a server that asks nobody who they are.
    #[must_use]
    pub fn login(&self, part: Part) -> Option<Login<'_>> {
        let has_own = self.properties.contains_key("alertmanager.uri")
            && self.properties.contains_key("alertmanager.auth.type");
        let whose = if part == Part::Alertmanager && has_own {
            "alertmanager"
        } else {
            "prometheus"
        };
        let property = |name: &str| {
            let value = self.properties.get(&format!("{whose}.auth.{name}"));
            value.map_or("", String::as_str)
        };
        match property("type").to_ascii_lowercase().as_str() {
            "basicauth" => Some(Login::Basic {
                name: property("username"),
                password: property("password"),
            }),
            "awssigv4" | "awssigv4auth" => Some(Login::Aws {
                region: property("region"),
                access_key: property("access_key"),
                secret_key: property("secret_key"),
            }),
            _ => None,
        }
    }
}

/// Refuses `properties` that miss something.
pub(super) fn check(properties: &BTreeMap<String, String>) -> Result<(), Fault> {
    let mut needed = of_login(properties, "prometheus")?;
    needed.push("prometheus.uri".to_owned());
    complete(properties, &needed)?;
    let of_alerts = of_login(properties, "alertmanager")?;
    complete(properties, &of_alerts)
}

/// The names of the properties that the login of `whose` needs.
fn of_login(properties: &BTreeMap<String, String>, whose: &str) -> Result<Vec<String>, Fault> {
    let Some(kind) = properties.get(&format!("{whose}.auth.type")) else {
        return Ok(Vec::new());
    };
    let needed = match kind.to_ascii_lowercase().as_str() {
        "basicauth" => &BASIC[..],
        "awssigv4" | "awssigv4auth" => &AWS[..],
        _ => {
            return Err(Fault::bad(format!(
                "AUTH Type : {kind} is not supported with Prometheus Connector"
            )));
        }
    };
    let names = needed.iter().map(|name| format!("{whose}.auth.{name}"));
    Ok(names.collect())
}

/// Refuses `properties` without one of `needed`, or with a long one.
fn complete(properties: &BTreeMap<String, String>, needed: &[String]) -> Result<(), Fault> {
    let named = |is_wrong: &dyn Fn(Option<&String>) -> bool| {
        let wrong = needed.iter().filter(|name| is_wrong(properties.get(*name)));
        wrong.cloned().collect::<Vec<_>>().join(", ")
    };
    let missing = named(&|value| value.is_none());
    let long = named(&|value| value.is_some_and(|value| value.chars().count() > LONGEST));
    let missing = (!missing.is_empty())
        .then(|| format!("Missing [{missing}] fields in the connector properties."));
    let long =
        (!long.is_empty()).then(|| format!("Fields [{long}] exceeds more than 1000 characters."));
    match (missing, long) {
        (None, None) => Ok(()),
        (missing, long) => Err(Fault::bad(
            missing.unwrap_or_default() + &long.unwrap_or_default(),
        )),
    }
}
