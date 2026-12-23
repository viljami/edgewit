//! The settings of a `saml` authenticator, with the plugin's names.

use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use serde::Deserialize;
use serde_json::{Map, Value};

use super::{Expiry, Idp, SKEW, Saml, Signer};
use crate::{
    authc::source::{Address, Tls},
    jwt::{Claims, Key},
};

/// How long the metadata of a provider may take.
const PATIENCE: Duration = Duration::from_secs(5);

/// How often the plugin asks for the metadata, which Edgewit decides itself.
const DECIDED_HERE: [&str; 3] = [
    "min_refresh_delay",
    "max_refresh_delay",
    "refresh_delay_factor",
];

/// The least length of `exchange_key`: whoever guesses it can sign in as anyone.
const SHORTEST_KEY: usize = 32;

/// What is known about the provider.
#[derive(Debug, Clone)]
pub enum Metadata {
    Known(Idp),
    /// It is asked at `idp.metadata_url`.
    At(Source),
}

/// Where the metadata of a provider is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub address: Address,
    pub tls: Tls,
    pub timeout: Duration,
    /// `idp.entity_id`: the metadata may describe several.
    pub entity_id: String,
}

impl Source {
    /// The provider in its metadata `text`.
    ///
    /// # Errors
    ///
    /// Why it cannot be used.
    pub fn read(&self, text: &str) -> Result<Idp, String> {
        Idp::read(text, &self.entity_id)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    idp: IdpSettings,
    sp: SpSettings,
    kibana_url: String,
    exchange_key: String,
    subject_key: Option<String>,
    roles_key: Option<String>,
    #[serde(alias = "roles_seperator")]
    roles_separator: Option<String>,
    #[serde(default)]
    jwt: JwtSettings,
}

#[derive(Deserialize)]
struct IdpSettings {
    entity_id: String,
    metadata_url: Option<String>,
    metadata_file: Option<PathBuf>,
    metadata_content: Option<String>,
    /// The settings of the connection to `metadata_url`.
    #[serde(flatten)]
    others: Map<String, Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SpSettings {
    entity_id: String,
    signature_private_key: Option<String>,
    signature_private_key_filepath: Option<PathBuf>,
    signature_algorithm: Option<String>,
    #[serde(default, rename = "forceAuthn")]
    force_authn: bool,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct JwtSettings {
    expiry: Option<String>,
    subject_key: Option<String>,
    roles_key: Option<String>,
}

impl Saml {
    /// The domain that `config` describes, whose relative paths start in `dir`.
    ///
    /// # Errors
    ///
    /// A setting that is unknown, missing or cannot be used, never with its value.
    pub fn new(config: Map<String, Value>, dir: &Path) -> Result<Self, String> {
        let mut config = Value::Object(config);
        forget_unset(&mut config);
        let settings: Settings = serde_json::from_value(config).map_err(|err| err.to_string())?;
        if settings.exchange_key.len() < SHORTEST_KEY {
            return Err(format!(
                "exchange_key is shorter than {SHORTEST_KEY} characters"
            ));
        }
        let sp = settings.sp;
        let key = match (sp.signature_private_key, sp.signature_private_key_filepath) {
            (Some(key), _) => Some(key),
            (None, Some(file)) => Some(content(dir, &file, "sp.signature_private_key_filepath")?),
            (None, None) => None,
        };
        let signer = key.map(|key| Signer::new(&key, sp.signature_algorithm.as_deref()));
        let given = |text: Option<String>| text.filter(|text| !text.is_empty());
        let jwt = settings.jwt;
        Ok(Self {
            metadata: settings.idp.read(dir)?,
            service: sp.entity_id,
            dashboards: settings.kibana_url.trim_end_matches('/').to_owned(),
            subject: given(settings.subject_key),
            roles: given(settings.roles_key),
            separator: given(settings.roles_separator),
            key: Key::from_secret(&settings.exchange_key),
            claims: Claims {
                subject: vec![jwt.subject_key.unwrap_or_else(|| "sub".to_owned())],
                roles: vec![jwt.roles_key.unwrap_or_else(|| "roles".to_owned())],
                skew: SKEW,
                ..Claims::default()
            },
            expiry: Expiry::read(jwt.expiry.as_deref())?,
            signer: signer.transpose()?,
            again: sp.force_authn,
        })
    }
}

impl IdpSettings {
    fn read(self, dir: &Path) -> Result<Metadata, String> {
        let mut others = self.others;
        others.retain(|name, _| !DECIDED_HERE.contains(&name.as_str()));
        let mut tls: Tls =
            serde_json::from_value(Value::Object(others)).map_err(|err| format!("idp: {err}"))?;
        tls.start_in(dir);
        let entity_id = self.entity_id;
        let known = |text: String, setting| {
            Idp::read(&text, &entity_id)
                .map(Metadata::Known)
                .map_err(|why| format!("{setting}: {why}"))
        };
        match (self.metadata_url, self.metadata_file, self.metadata_content) {
            (Some(url), None, None) => Ok(Metadata::At(Source {
                address: Address::read(&url).map_err(|why| format!("idp.metadata_url: {why}"))?,
                tls,
                timeout: PATIENCE,
                entity_id,
            })),
            (None, Some(file), None) => known(
                content(dir, &file, "idp.metadata_file")?,
                "idp.metadata_file",
            ),
            (None, None, Some(text)) => known(text, "idp.metadata_content"),
            _ => Err(
                "set one of idp.metadata_url, idp.metadata_file and idp.metadata_content"
                    .to_owned(),
            ),
        }
    }
}

/// Leaves out the settings without a value, which YAML makes of `name:`.
fn forget_unset(value: &mut Value) {
    if let Value::Object(settings) = value {
        settings.retain(|_, value| !value.is_null());
        settings.values_mut().for_each(forget_unset);
    }
}

fn content(dir: &Path, file: &Path, setting: &str) -> Result<String, String> {
    let path = dir.join(file);
    fs::read_to_string(&path)
        .map_err(|err| format!("cannot read {setting} {}: {err}", path.display()))
}

impl Expiry {
    /// `AUTO`, `NOW` or `SESSION`, and minutes to add, as in `NOW + 30`.
    pub(super) fn read(text: Option<&str>) -> Result<Self, String> {
        const UNSET: i64 = 60 * 60;
        let text = text.unwrap_or("AUTO");
        let (base, minutes) = match text.split_once('+') {
            Some((base, minutes)) => (base, Some(minutes)),
            None => (text, None),
        };
        let after = match minutes.map(|minutes| minutes.trim().parse::<u32>()) {
            None => None,
            Some(Ok(minutes)) => Some(i64::from(minutes) * 60),
            Some(Err(_)) => return Err(format!("jwt.expiry [{text}] adds no number of minutes")),
        };
        match base.trim().to_ascii_uppercase().as_str() {
            "AUTO" => Ok(Self::Auto(after.unwrap_or(UNSET))),
            "NOW" => Ok(Self::Now(after.unwrap_or(UNSET))),
            "SESSION" => Ok(Self::Session(after.unwrap_or(0))),
            _ => Err(format!("jwt.expiry [{text}] is not AUTO, NOW or SESSION")),
        }
    }
}

#[cfg(test)]
pub(super) mod tests;
