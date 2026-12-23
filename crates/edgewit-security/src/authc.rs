//! How users sign in: the authentication domains of the security plugin's `config.yml` (`config.dynamic.authc`), tried in
//! their `order`. Without the file, HTTP Basic with internal users.
//! <https://docs.opensearch.org/latest/security/configuration/configuration/>
//!
//! A domain that is on and that Edgewit cannot honor is an error, never ignored.

mod env;
mod jwt;
mod source;

use std::{fs, io, path::Path};

use serde::Deserialize;
use serde_json::{Map, Value};

pub use self::{
    env::Variables,
    jwt::Jwt,
    source::{Address, KeySource, Tls},
};
use crate::files::{self, LoadError};

pub const FILE: &str = "config.yml";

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
}

/// The domains to try, in order.
#[derive(Debug, Clone)]
pub struct Authc {
    pub domains: Vec<Domain>,
    /// The sections of the file that Edgewit reads from its own settings instead.
    pub unread: Vec<String>,
}

impl Default for Authc {
    fn default() -> Self {
        Self {
            domains: vec![Domain {
                name: "basic_internal_auth_domain".to_owned(),
                challenge: true,
                method: Method::Internal,
            }],
            unread: Vec::new(),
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
    dynamic: Dynamic,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Dynamic {
    http: Http,
    authc: Map<String, Value>,
    disable_rest_auth: bool,
    #[serde(flatten)]
    others: Map<String, Value>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Http {
    anonymous_auth_enabled: bool,
    xff: Xff,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Xff {
    enabled: bool,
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
    let dynamic = config.dynamic;
    for (is_on, what) in [
        (
            dynamic.http.anonymous_auth_enabled,
            "http.anonymous_auth_enabled",
        ),
        (dynamic.http.xff.enabled, "http.xff.enabled"),
        (dynamic.disable_rest_auth, "disable_rest_auth"),
    ] {
        if is_on {
            return Err(refused(format!("{what} is not supported: set it to false")));
        }
    }

    let mut domains = Vec::new();
    for (name, mut value) in dynamic.authc {
        let refused = |why: String| refused(format!("authc.{name}: {why}"));
        if value.get("http_enabled") == Some(&Value::Bool(false)) {
            continue;
        }
        env::fill(&mut value, variables).map_err(refused)?;
        let file: DomainFile =
            serde_json::from_value(value).map_err(|err| refused(err.to_string()))?;
        if file.http_enabled {
            domains.push((
                file.order,
                domain(name.clone(), file, dir).map_err(refused)?,
            ));
        }
    }
    if domains.is_empty() {
        return Err(refused(
            "no authentication domain in authc is on".to_owned(),
        ));
    }
    domains.sort_by_key(|(order, _)| *order);
    Ok(Authc {
        domains: domains.into_iter().map(|(_, domain)| domain).collect(),
        unread: dynamic.others.into_iter().map(|(name, _)| name).collect(),
    })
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
        ("jwt" | "openid", "noop") => Method::Jwt(Box::new(Jwt::new(
            kind == "openid",
            config.unwrap_or_default(),
            dir,
        )?)),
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
