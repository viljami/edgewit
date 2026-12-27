//! How users sign in: the authentication domains of the security plugin's `config.yml` (`config.dynamic.authc`), tried in
//! their `order`. Without the file, HTTP Basic with internal users.
//! <https://docs.opensearch.org/latest/security/configuration/configuration/>
//!
//! A domain that is on and that Edgewit cannot honor is an error, never ignored.

mod client_cert;
mod env;
mod given;
mod jwt;
mod kerberos;
pub mod ldap;
mod proxy;
pub mod saml;
mod shown;
mod source;

use std::{fs, io, path::Path, sync::Arc};

use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Map, Value};

pub use self::{
    client_cert::ClientCert,
    env::Variables,
    given::{Given, HeldBack},
    jwt::Jwt,
    kerberos::Kerberos,
    ldap::Ldap,
    proxy::{Proxy, Xff},
    saml::Saml,
    shown::is_within,
    source::{Address, KeySource, Tls},
};
use crate::{
    files::{self, LoadError},
    onbehalf,
};

pub const FILE: &str = "config.yml";

/// The domain of the internal users when there is no file.
const INTERNAL: &str = "basic_internal_auth_domain";

/// One way to sign in.
#[derive(Debug, Clone)]
pub struct Domain {
    pub name: String,
    /// Whether a request without this domain's credentials is asked for them at once, instead of trying the next domain.
    pub challenge: bool,
    pub method: Method,
}

#[derive(Debug, Clone)]
pub enum Method {
    /// HTTP Basic with the name and password of an internal user.
    Internal,
    Jwt(Box<Jwt>),
    /// A SAML 2.0 identity provider.
    Saml(Box<Saml>),
    /// HTTP Basic with the name and password of a user in a directory.
    Ldap(Box<Ldap>),
    /// A proxy in front of Edgewit that names the user in headers.
    Proxy(Box<Proxy>),
    /// A certificate that the client shows in the TLS handshake.
    ClientCert(Box<ClientCert>),
    /// A Kerberos ticket.
    Kerberos(Kerberos),
}

/// What a request gets that reads indices, some of which its user may not read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum OnForbidden {
    /// A 403.
    #[default]
    Refuse,
    /// An answer about the others (`do_not_fail_on_forbidden`), and a 403 when there are none.
    LeaveOut,
    /// An answer about the others, and an empty one when there are none (`do_not_fail_on_forbidden_empty`).
    LeaveOutAll,
}

/// The domains to try, in order.
#[derive(Debug, Clone)]
pub struct Authc {
    pub domains: Vec<Domain>,
    /// Where users get more backend roles from, whichever domain signed them in (`authz`), by name.
    pub roles: Vec<(String, ldap::Roles)>,
    /// Whether a request without credentials runs as [`crate::user::User::anonymous`] (`http.anonymous_auth_enabled`).
    pub anonymous: bool,
    /// How to find the client behind a proxy (`http.xff`), when that is on.
    pub xff: Option<Xff>,
    /// What a request gets that names indices its user may not read, beside others.
    pub on_forbidden: OnForbidden,
    /// The keys of the tokens on behalf of users (`on_behalf_of`), when those are on.
    pub on_behalf: Option<Arc<onbehalf::Keys>>,
    /// The sections of the file that Edgewit reads from its own settings instead.
    pub unread: Vec<String>,
    /// `config.dynamic` as the REST API shows it, without secrets.
    pub shown: Value,
    /// `config.dynamic` as it was given.
    pub given: Given,
}

impl Default for Authc {
    fn default() -> Self {
        Self {
            domains: vec![Domain {
                name: INTERNAL.to_owned(),
                challenge: true,
                method: Method::Internal,
            }],
            roles: Vec::new(),
            anonymous: false,
            xff: None,
            on_forbidden: OnForbidden::default(),
            on_behalf: None,
            unread: Vec::new(),
            shown: shown::without_file(),
            given: Given::default(),
        }
    }
}

#[derive(Deserialize)]
struct File {
    config: Config,
}

#[derive(Deserialize)]
struct Config {
    #[serde(default)]
    dynamic: Map<String, Value>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Dynamic {
    http: Http,
    authc: Map<String, Value>,
    authz: Map<String, Value>,
    disable_rest_auth: bool,
    do_not_fail_on_forbidden: bool,
    do_not_fail_on_forbidden_empty: bool,
    on_behalf_of: Option<Value>,
    #[serde(flatten)]
    others: Map<String, Value>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Http {
    anonymous_auth_enabled: bool,
    xff: Map<String, Value>,
}

#[derive(Deserialize)]
struct DomainFile {
    #[serde(default = "on")]
    http_enabled: bool,
    #[serde(default)]
    order: i64,
    http_authenticator: Part,
    #[serde(default = "Part::internal")]
    authentication_backend: Part,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RolesFile {
    authorization_backend: Part,
    #[serde(rename = "http_enabled")]
    _http_enabled: Option<Value>,
    #[serde(rename = "transport_enabled")]
    _transport_enabled: Option<Value>,
    #[serde(rename = "description")]
    _description: Option<Value>,
}

/// An authenticator or a backend: its type and settings.
#[derive(Deserialize)]
struct Part {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default = "on")]
    challenge: bool,
    #[serde(default)]
    config: Option<Map<String, Value>>,
}

impl Part {
    fn internal() -> Self {
        Self {
            kind: "intern".to_owned(),
            challenge: true,
            config: None,
        }
    }
}

fn on() -> bool {
    true
}

/// The domains of `config.yml` in `dir`; HTTP Basic with internal users without the file.
///
/// # Errors
///
/// A file that cannot be read or parsed, or that asks for something Edgewit does not have.
pub fn read(dir: &Path, variables: Variables<'_>) -> Result<Authc, LoadError> {
    let path = dir.join(FILE);
    match fs::read_to_string(&path) {
        Ok(text) => parse(&text, dir, variables),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Authc::default()),
        Err(err) => Err(LoadError(format!("cannot read {}: {err}", path.display()))),
    }
}

/// The domains of the file `text`, whose relative paths start in `dir`.
///
/// # Errors
///
/// See [`read`].
pub fn parse(text: &str, dir: &Path, variables: Variables<'_>) -> Result<Authc, LoadError> {
    let refused = |why: String| LoadError(format!("{FILE}: {why}"));
    let mut value: Value =
        serde_saphyr::from_str(text).map_err(|err| refused(format!("not valid YAML: {err}")))?;
    let meta = value.as_object_mut().and_then(|file| file.remove("_meta"));
    files::check_meta(FILE, "config", meta)?;
    let File { config } =
        serde_json::from_value(value).map_err(|err| refused(format!("config: {err}")))?;
    from_dynamic(config.dynamic, dir, variables).map_err(refused)
}

/// The domains of `given`, the section `config.dynamic` of the file, whose relative paths start in `dir`.
///
/// # Errors
///
/// It asks for something Edgewit does not have. No value of a variable is told.
pub fn from_dynamic(
    given: Map<String, Value>,
    dir: &Path,
    variables: Variables<'_>,
) -> Result<Authc, String> {
    let told = env::Told::default();
    told.while_reading(variables, |variables| domains(given, dir, variables))
}

fn domains(
    given: Map<String, Value>,
    dir: &Path,
    variables: Variables<'_>,
) -> Result<Authc, String> {
    let shown = shown::dynamic(Some(&given));
    let dynamic: Dynamic = serde_json::from_value(Value::Object(given.clone()))
        .map_err(|err| format!("config: {err}"))?;
    if dynamic.disable_rest_auth {
        return Err("disable_rest_auth is not supported: set it to false".to_owned());
    }
    // One that is off may say anything, as a domain may.
    let xff = dynamic.http.xff;
    let xff = match xff.get("enabled") {
        Some(Value::Bool(true)) => Some(Xff::new(xff)?),
        _ => None,
    };

    let mut domains = Vec::new();
    for (name, value) in dynamic.authc.into_iter().filter(is_on) {
        let refused = |why: String| format!("authc.{name}: {why}");
        let file: DomainFile = section(value, variables).map_err(refused)?;
        if file.http_enabled {
            let order = file.order;
            let domain = domain(name.clone(), file, dir).map_err(refused)?;
            if matches!(domain.method, Method::Proxy(_)) && xff.is_none() {
                return Err(refused(
                    "a proxy needs http.xff.enabled, and its address in http.xff.internalProxies"
                        .to_owned(),
                ));
            }
            domains.push((order, domain));
        }
    }
    if domains.is_empty() {
        return Err("no authentication domain in authc is on".to_owned());
    }
    domains.sort_by_key(|(order, _)| *order);
    let mut roles = Vec::new();
    for (name, value) in dynamic.authz.into_iter().filter(is_on) {
        let refused = |why: String| format!("authz.{name}: {why}");
        let RolesFile {
            authorization_backend: Part { kind, config, .. },
            ..
        } = section(value, variables).map_err(refused)?;
        match kind.as_str() {
            "ldap" => {
                let source = ldap::Roles::new(config.unwrap_or_default(), dir).map_err(refused)?;
                roles.push((name, source));
            }
            // The internal users have their roles from signing in.
            "noop" | "intern" => {}
            _ => {
                return Err(refused(format!(
                    "the authorization_backend [{kind}] is not supported: set http_enabled to false"
                )));
            }
        }
    }
    let on_behalf = match dynamic.on_behalf_of {
        Some(value) if value.get("enabled") == Some(&Value::Bool(true)) => {
            let keys = section(value, variables).and_then(onbehalf::Keys::new);
            Some(keys.map_err(|why| format!("on_behalf_of: {why}"))?)
        }
        _ => None,
    };
    Ok(Authc {
        domains: domains.into_iter().map(|(_, domain)| domain).collect(),
        roles,
        anonymous: dynamic.http.anonymous_auth_enabled,
        xff,
        on_forbidden: match (
            dynamic.do_not_fail_on_forbidden,
            dynamic.do_not_fail_on_forbidden_empty,
        ) {
            (false, _) => OnForbidden::Refuse,
            (true, false) => OnForbidden::LeaveOut,
            (true, true) => OnForbidden::LeaveOutAll,
        },
        on_behalf: on_behalf.map(Arc::new),
        unread: dynamic.others.into_iter().map(|(name, _)| name).collect(),
        shown,
        given: Given(given),
    })
}

/// Whether a domain is on. One that is off may say anything.
fn is_on((_, domain): &(String, Value)) -> bool {
    domain.get("http_enabled") != Some(&Value::Bool(false))
}

/// The section `value` with its variables filled in.
fn section<T: DeserializeOwned>(mut value: Value, variables: Variables<'_>) -> Result<T, String> {
    env::fill(&mut value, variables)?;
    serde_json::from_value(value).map_err(|err| err.to_string())
}

fn domain(name: String, file: DomainFile, dir: &Path) -> Result<Domain, String> {
    let Part {
        kind,
        challenge,
        config,
    } = file.http_authenticator;
    let backend = file.authentication_backend.kind;
    let method = match (kind.as_str(), backend.as_str()) {
        ("basic", "intern" | "internal") => Method::Internal,
        ("basic", "ldap") => {
            let config = file.authentication_backend.config.unwrap_or_default();
            Method::Ldap(Box::new(Ldap::new(config, dir)?))
        }
        ("jwt" | "openid", "noop") => Method::Jwt(Box::new(Jwt::new(
            kind == "openid",
            config.unwrap_or_default(),
            dir,
        )?)),
        ("proxy" | "extended-proxy", "noop") => Method::Proxy(Box::new(Proxy::new(
            kind == "extended-proxy",
            config.unwrap_or_default(),
        )?)),
        ("clientcert", "noop") => {
            Method::ClientCert(Box::new(ClientCert::new(config.unwrap_or_default())?))
        }
        ("kerberos", "noop") => Method::Kerberos(Kerberos::new(config.unwrap_or_default())?),
        ("saml", "noop") => Method::Saml(Box::new(Saml::new(config.unwrap_or_default(), dir)?)),
        _ => {
            return Err(format!(
                "the http_authenticator [{kind}] with the authentication_backend [{backend}] is not supported: set \
                 http_enabled to false"
            ));
        }
    };
    Ok(Domain {
        name,
        challenge,
        method,
    })
}

#[cfg(test)]
mod tests;
