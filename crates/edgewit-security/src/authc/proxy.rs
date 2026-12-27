//! Users whom a proxy in front of Edgewit has signed in and names in headers (`proxy` and `extended-proxy`), and the
//! address of the client that it asks for (`http.xff`). Only the headers of a known proxy count.
//! <https://docs.opensearch.org/latest/security/authentication-backends/proxy/>

use std::{collections::BTreeMap, net::IpAddr};

use regex::Regex;
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::user::User;

/// OpenSearch's `internalProxies`: the private networks and the node itself.
pub(super) const PROXIES: &str = r"10\.\d{1,3}\.\d{1,3}\.\d{1,3}|192\.168\.\d{1,3}\.\d{1,3}|169\.254\.\d{1,3}\.\d{1,3}|127\.\d{1,3}\.\d{1,3}\.\d{1,3}|172\.1[6-9]\.\d{1,3}\.\d{1,3}|172\.2[0-9]\.\d{1,3}\.\d{1,3}|172\.3[0-1]\.\d{1,3}\.\d{1,3}";

/// How to find the address of a client behind a proxy.
#[derive(Debug, Clone)]
pub struct Xff {
    proxies: Regex,
    /// The header with the addresses that a request came through, in lower case.
    pub header: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct XffSettings {
    #[serde(rename = "enabled")]
    _enabled: Option<Value>,
    internal_proxies: Option<String>,
    remote_ip_header: Option<String>,
}

impl Xff {
    /// The section `http.xff`.
    ///
    /// # Errors
    ///
    /// A setting that is unknown or cannot be used.
    pub fn new(config: Map<String, Value>) -> Result<Self, String> {
        let settings: XffSettings = serde_json::from_value(Value::Object(config))
            .map_err(|err| format!("http.xff: {err}"))?;
        let proxies = settings.internal_proxies.as_deref().unwrap_or(PROXIES);
        Ok(Self {
            proxies: Regex::new(&format!("^(?:{proxies})$"))
                .map_err(|err| format!("http.xff.internalProxies: {err}"))?,
            header: settings
                .remote_ip_header
                .unwrap_or_else(|| "x-forwarded-for".to_owned())
                .to_ascii_lowercase(),
        })
    }

    /// The client that `peer` asks for, if `peer` is a proxy and says so in the `forwarded` headers: the last address in
    /// them that is no proxy itself, since a client can write what it likes in front.
    ///
    /// # Errors
    ///
    /// The proxy names something that is no address, in OpenSearch's words.
    pub fn client<'a>(
        &self,
        peer: IpAddr,
        forwarded: impl DoubleEndedIterator<Item = &'a str>,
    ) -> Result<Option<IpAddr>, String> {
        if !self.is_proxy(peer) {
            return Ok(None);
        }
        let addresses = forwarded
            .rev()
            .filter(|value| !value.is_empty())
            .flat_map(|value| value.rsplit(',').map(str::trim));
        let mut client = None;
        for address in addresses {
            let address = address
                .parse()
                .map_err(|_| format!("Cannot resolve address {address}"))?;
            client = Some(address);
            if !self.is_proxy(address) {
                break;
            }
        }
        Ok(client)
    }

    fn is_proxy(&self, address: IpAddr) -> bool {
        let address = address.to_canonical();
        let is_named = |text: &str| self.proxies.is_match(text);
        is_named(&address.to_string())
            || matches!(address, IpAddr::V6(address) if {
                let groups = address.segments().map(|group| format!("{group:x}"));
                is_named(&groups.join(":"))
            })
    }
}

/// The headers in which a proxy names a user.
#[derive(Debug, Clone)]
pub struct Proxy {
    user: String,
    roles: Option<String>,
    separator: Regex,
    /// What the names of the headers with attributes start with.
    attributes: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    user_header: Option<String>,
    roles_header: Option<String>,
    roles_separator: Option<String>,
    attr_header_prefix: Option<String>,
}

impl Proxy {
    /// The domain that `config` describes, of the type `extended-proxy` or else `proxy`.
    ///
    /// # Errors
    ///
    /// A setting that is unknown, missing or cannot be used.
    pub fn new(is_extended: bool, config: Map<String, Value>) -> Result<Self, String> {
        let settings: Settings =
            serde_json::from_value(Value::Object(config)).map_err(|err| err.to_string())?;
        let header = |name: Option<String>| {
            name.map(|name| name.to_ascii_lowercase())
                .filter(|name| !name.is_empty())
        };
        let attributes = header(settings.attr_header_prefix);
        if attributes.is_some() && !is_extended {
            return Err("attr_header_prefix needs the type extended-proxy".to_owned());
        }
        let separator = settings.roles_separator.as_deref().unwrap_or(",");
        Ok(Self {
            user: header(settings.user_header).ok_or("user_header is missing")?,
            roles: header(settings.roles_header),
            separator: Regex::new(separator).map_err(|err| format!("roles_separator: {err}"))?,
            attributes,
        })
    }

    /// Whether the header `name`, in lower case, says something about the user.
    #[must_use]
    pub fn reads(&self, name: &str) -> bool {
        name == self.user || self.roles.as_deref() == Some(name) || self.attribute(name).is_some()
    }

    fn attribute<'a>(&self, name: &'a str) -> Option<&'a str> {
        name.strip_prefix(self.attributes.as_deref()?)
    }

    /// The user that `headers`, with names in lower case, name. Of a header that comes twice the last one counts, which a
    /// proxy added behind that of the client.
    #[must_use]
    pub fn user<N: AsRef<str>, V: AsRef<str>>(&self, headers: &[(N, V)]) -> Option<User> {
        let last = |wanted: &str| {
            let mut found = headers.iter().rev();
            found
                .find(|(name, _)| name.as_ref() == wanted)
                .map(|(_, value)| value.as_ref())
        };
        let name = last(&self.user).filter(|name| !name.is_empty())?;
        let roles = self.roles.as_deref().and_then(last).unwrap_or_default();
        let mut backend_roles: Vec<String> = Vec::new();
        for role in self.separator.split(roles).map(str::trim) {
            if !role.is_empty() && !backend_roles.iter().any(|known| known == role) {
                backend_roles.push(role.to_owned());
            }
        }
        let mut attributes = BTreeMap::new();
        if self.attributes.is_some() {
            attributes.insert("attr.proxy.username".to_owned(), name.to_owned());
        }
        for (header, value) in headers {
            if let Some(attribute) = self.attribute(header.as_ref()) {
                attributes
                    .entry(format!("attr.proxy.{attribute}"))
                    .and_modify(|values| {
                        values.push(',');
                        values.push_str(value.as_ref());
                    })
                    .or_insert_with(|| value.as_ref().to_owned());
            }
        }
        Some(User {
            name: name.to_owned(),
            backend_roles,
            attributes,
            security_roles: Vec::new(),
        })
    }
}

#[cfg(test)]
mod tests;
