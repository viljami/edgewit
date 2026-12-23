//! The settings of an `ldap` backend, with the plugin's names and defaults, each taken once: one that is left is unknown.

use std::{path::Path, time::Duration};

use serde_json::{Map, Value};

use super::{Base, Server, Tls, Users};

/// Settings without an effect here: how the plugin keeps connections open (Edgewit asks the directory once an hour for
/// each user), and what rustls decides.
const IGNORED: [&str; 7] = [
    "connection_strategy",
    "follow_referrals",
    "fakelogin_enabled",
    "fakelogin_dn",
    "fakelogin_password",
    "enabled_ssl_ciphers",
    "enabled_ssl_protocols",
];

/// What only the other of the two backends reads. OpenSearch's own example gives both the same settings.
const OF_USERS: [&str; 4] = [
    "username_attribute",
    "custom_attr_maxval_len",
    "custom_attr_allowlist",
    "custom_attr_whitelist",
];
const OF_ROLES: [&str; 12] = [
    "rolebase",
    "rolesearch",
    "roles",
    "rolesearch_enabled",
    "rolename",
    "userroleattribute",
    "userrolename",
    "resolve_nested_roles",
    "max_nested_depth",
    "nested_role_filter",
    "skip_users",
    "exclude_roles",
];

pub struct Settings(Map<String, Value>);

impl Settings {
    pub fn of_users(config: Map<String, Value>) -> Self {
        Self::without(config, &OF_ROLES)
    }

    pub fn of_roles(config: Map<String, Value>) -> Self {
        Self::without(config, &OF_USERS)
    }

    fn without(mut config: Map<String, Value>, others: &[&str]) -> Self {
        config.retain(|name, value| {
            let name = name.as_str();
            let is_pool = name.split('.').next() == Some("pool") || name == "pruning.period";
            !is_pool && !IGNORED.contains(&name) && !others.contains(&name) && !value.is_null()
        });
        Self(config)
    }

    /// The setting `name` as `read` reads it; never says its value, which may be a password.
    fn take<T>(
        &mut self,
        name: &str,
        kind: &str,
        read: impl Fn(&Value) -> Option<T>,
    ) -> Result<Option<T>, String> {
        let value = self.0.remove(name);
        value
            .map(|value| read(&value).ok_or_else(|| format!("{name} is not {kind}")))
            .transpose()
    }

    pub fn text(&mut self, name: &str) -> Result<Option<String>, String> {
        self.take(name, "a text", text)
    }

    pub fn flag(&mut self, name: &str, unset: bool) -> Result<bool, String> {
        let flag = self.take(name, "true or false", Value::as_bool)?;
        Ok(flag.unwrap_or(unset))
    }

    pub fn number(&mut self, name: &str) -> Result<Option<u64>, String> {
        self.take(name, "a whole number", Value::as_u64)
    }

    /// A list, or its only value.
    pub fn list(&mut self, name: &str) -> Result<Option<Vec<String>>, String> {
        self.take(name, "a list of texts", |value| match value {
            Value::Array(values) => values.iter().map(text).collect(),
            _ => Some(vec![text(value)?]),
        })
    }

    pub fn server(&mut self, dir: &Path) -> Result<Server, String> {
        if self.flag("trust_all", false)? {
            return Err(
                "trust_all is not supported: name the authority of the directory in pemtrustedcas_filepath"
                    .to_owned(),
            );
        }
        let is_tls = self.flag("enable_ssl", false)?;
        let start_tls = self.flag("enable_start_tls", false)?;
        if is_tls && start_tls {
            return Err("enable_ssl and enable_start_tls exclude each other".to_owned());
        }
        let hosts = self.list("hosts")?;
        let hosts = hosts.unwrap_or_else(|| vec!["localhost".to_owned()]);
        if hosts.is_empty() {
            return Err("hosts is empty".to_owned());
        }
        let scheme = if is_tls { "ldaps" } else { "ldap" };
        let mut file = |name| Ok::<_, String>(self.text(name)?.map(Into::into));
        let (authority, certificate, key) = (
            file("pemtrustedcas_filepath")?,
            file("pemcert_filepath")?,
            file("pemkey_filepath")?,
        );
        let mut tls = Tls {
            enable_ssl: is_tls || start_tls,
            verify_hostnames: self.flag("verify_hostnames", true)?,
            pemtrustedcas_filepath: authority,
            enable_ssl_client_auth: self.flag("enable_ssl_client_auth", false)?,
            pemcert_filepath: certificate,
            pemkey_filepath: key,
        };
        tls.start_in(dir);
        let password = self.text("password")?.unwrap_or_default();
        Ok(Server {
            urls: hosts
                .iter()
                .map(|host| format!("{scheme}://{host}"))
                .collect(),
            start_tls,
            tls,
            bind: self.text("bind_dn")?.map(|name| (name, password)),
            connect_timeout: Duration::from_millis(self.number("connect_timeout")?.unwrap_or(5000)),
            response_timeout: self
                .number("response_timeout")?
                .filter(|time| *time > 0)
                .map(Duration::from_millis),
        })
    }

    pub fn users(&mut self) -> Result<Users, String> {
        Ok(Users {
            bases: self.bases("users", "userbase", ("usersearch", "(sAMAccountName={0})"))?,
            all: self.flag("search_all_bases", false)?,
        })
    }

    /// The places under `several`, by their `order`, or the only one, `base`.
    pub fn bases(
        &mut self,
        several: &str,
        base: &str,
        (filter, unset): (&str, &str),
    ) -> Result<Vec<Base>, String> {
        let base = self.text(base)?.unwrap_or_default();
        let filter = self.text(filter)?.unwrap_or_else(|| unset.to_owned());
        let places = self.take(several, "a list of places with base and search", |value| {
            let places = value.as_object()?.values();
            let places = places.map(|place| {
                let place = place.as_object()?;
                let text = |name| {
                    place
                        .get(name)
                        .map_or(Some(None), |value| text(value).map(Some))
                };
                let order = place.get("order").and_then(Value::as_i64);
                let found = Base {
                    base: text("base")?.unwrap_or_default(),
                    filter: text("search")?.unwrap_or_else(|| filter.clone()),
                };
                Some((order.unwrap_or_default(), found))
            });
            places.collect::<Option<Vec<_>>>()
        })?;
        let mut places = places.unwrap_or_default();
        if places.is_empty() {
            return Ok(vec![Base { base, filter }]);
        }
        places.sort_by_key(|(order, _)| *order);
        Ok(places.into_iter().map(|(_, place)| place).collect())
    }

    /// Refuses what was not taken.
    pub fn finish(self) -> Result<(), String> {
        match self.0.keys().next() {
            Some(name) => Err(format!("unknown setting {name}")),
            None => Ok(()),
        }
    }
}

/// A text, or a number that YAML made of one.
fn text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}
