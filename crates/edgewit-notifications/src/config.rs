//! One configuration: a channel, or what mail channels are made of (a mail server, a group of addresses).

use std::collections::BTreeMap;

use http::{HeaderName, HeaderValue, Uri};
use serde_json::{Map, Value, json};

use crate::Refusal;

/// The types a configuration may have, in the plugin's order. `sns` and `ses_account` are left out: they sign in at
/// AWS.
pub const KINDS: &[&str] = &[
    "slack",
    "chime",
    "microsoft_teams",
    "webhook",
    "email",
    "smtp_account",
    "email_group",
];

/// The types of the plugin that Edgewit does not have.
const AWS: &[&str] = &["sns", "ses_account"];

/// One configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub name: String,
    pub description: String,
    pub enabled: bool,
    pub body: Body,
}

/// What a configuration holds under the name of its type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Body {
    Slack(Uri),
    Chime(Uri),
    Teams(Uri),
    Webhook(Webhook),
    Email(Email),
    Smtp(Smtp),
    Group(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Webhook {
    pub url: Uri,
    pub headers: BTreeMap<String, String>,
    /// `POST`, `PUT` or `PATCH`.
    pub method: String,
}

/// A channel that sends mail: the ids of its server and its groups, and addresses of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Email {
    pub account: String,
    pub recipients: Vec<String>,
    pub groups: Vec<String>,
}

/// A mail server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Smtp {
    pub host: String,
    pub port: u16,
    pub tls: Tls,
    pub from: String,
}

/// How the connection to a mail server is encrypted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tls {
    None,
    /// From the start.
    Ssl,
    /// Once the server has said hello.
    StartTls,
}

impl Tls {
    /// The setting's names, with what each means.
    const NAMES: [(&'static str, Self); 3] = [
        ("none", Self::None),
        ("ssl", Self::Ssl),
        ("start_tls", Self::StartTls),
    ];

    fn name(self) -> &'static str {
        Self::NAMES
            .iter()
            .find(|(_, tls)| *tls == self)
            .map_or("", |(name, _)| name)
    }
}

impl Body {
    /// The type's name.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Slack(_) => "slack",
            Self::Chime(_) => "chime",
            Self::Teams(_) => "microsoft_teams",
            Self::Webhook(_) => "webhook",
            Self::Email(_) => "email",
            Self::Smtp(_) => "smtp_account",
            Self::Group(_) => "email_group",
        }
    }

    /// Whether messages can be sent to it.
    #[must_use]
    pub fn is_channel(&self) -> bool {
        !matches!(self, Self::Smtp(_) | Self::Group(_))
    }

    fn parse(kind: &str, body: &Map<String, Value>) -> Result<Self, Refusal> {
        Ok(match kind {
            "slack" => Self::Slack(slack(url(body)?)?),
            "chime" => Self::Chime(chime(url(body)?)?),
            "microsoft_teams" => Self::Teams(teams(url(body)?)?),
            "webhook" => Self::Webhook(webhook(body)?),
            "email" => Self::Email(Email {
                account: text(body, "email_account_id")?.to_owned(),
                recipients: recipients(body)?.unwrap_or_default(),
                groups: groups(body)?,
            }),
            "smtp_account" => Self::Smtp(smtp(body)?),
            _ => Self::Group(recipients(body)?.ok_or_else(|| absent("recipient_list"))?),
        })
    }

    fn render(&self) -> Value {
        let list = |addresses: &[String]| -> Vec<Value> {
            let addresses = addresses.iter();
            addresses.map(|to| json!({"recipient": to})).collect()
        };
        match self {
            Self::Slack(url) | Self::Chime(url) | Self::Teams(url) => {
                json!({"url": url.to_string()})
            }
            Self::Webhook(hook) => json!({
                "url": hook.url.to_string(),
                "header_params": hook.headers,
                "method": hook.method,
            }),
            Self::Email(email) => json!({
                "email_account_id": email.account,
                "recipient_list": list(&email.recipients),
                "email_group_id_list": email.groups,
            }),
            Self::Smtp(server) => json!({
                "host": server.host,
                "port": server.port,
                "method": server.tls.name(),
                "from_address": server.from,
            }),
            Self::Group(recipients) => json!({"recipient_list": list(recipients)}),
        }
    }
}

impl Config {
    /// The configuration that `config` describes, as a request gives it. Unknown fields are ignored, as the plugin does.
    ///
    /// # Errors
    ///
    /// A field that is missing or cannot be used, a type Edgewit does not have.
    pub fn parse(config: &Value) -> Result<Self, Refusal> {
        let empty = Map::new();
        let fields = config.as_object().unwrap_or(&empty);
        let name = text(fields, "name")?;
        if name.is_empty() {
            return Err(Refusal::bad("name is null or empty"));
        }
        let kind = text(fields, "config_type")?;
        if AWS.contains(&kind) {
            let reason = format!("NotificationConfig with type {kind} is not supported by Edgewit");
            return Err(Refusal::status(406, reason));
        }
        if !KINDS.contains(&kind) {
            let reason = "NotificationConfig with type NONE is not acceptable";
            return Err(Refusal::status(406, reason));
        }
        let body = fields
            .get(kind)
            .and_then(Value::as_object)
            .ok_or_else(|| Refusal::bad(format!("ConfigType: {kind} and data doesn't match")))?;
        let enabled = match fields.get("is_enabled") {
            None => true,
            Some(value) => value
                .as_bool()
                .ok_or_else(|| Refusal::bad("is_enabled must be true or false"))?,
        };
        let description = fields.get("description").and_then(Value::as_str);
        Ok(Self {
            name: name.to_owned(),
            description: description.unwrap_or_default().to_owned(),
            enabled,
            body: Body::parse(kind, body)?,
        })
    }

    /// The configuration as the API shows it, and as it is stored.
    #[must_use]
    pub fn render(&self) -> Value {
        let kind = self.body.kind();
        json!({
            "name": self.name,
            "description": self.description,
            "config_type": kind,
            "is_enabled": self.enabled,
            kind: self.body.render(),
        })
    }
}

fn absent(field: &str) -> Refusal {
    Refusal::bad(format!("{field} field absent"))
}

fn text<'a>(fields: &'a Map<String, Value>, field: &str) -> Result<&'a str, Refusal> {
    match fields.get(field) {
        None | Some(Value::Null) => Err(absent(field)),
        Some(value) => value
            .as_str()
            .ok_or_else(|| Refusal::bad(format!("{field} must be a text"))),
    }
}

/// The `url` of `fields`: `http` or `https`, with a host and without credentials.
fn url(fields: &Map<String, Value>) -> Result<Uri, Refusal> {
    let url = text(fields, "url")?.parse::<Uri>().ok();
    url.filter(|url| {
        matches!(url.scheme_str(), Some("http" | "https"))
            && url.host().is_some_and(|host| !host.is_empty())
            && url
                .authority()
                .is_some_and(|authority| !authority.as_str().contains('@'))
    })
    .ok_or_else(|| Refusal::bad("Invalid URL or unsupported"))
}

/// Whether `url` is encrypted, and what `fits` says of its host.
fn is_at(url: &Uri, fits: impl Fn(&str) -> bool) -> bool {
    url.scheme_str() == Some("https") && url.host().is_some_and(fits)
}

fn slack(url: Uri) -> Result<Uri, Refusal> {
    let known = |host: &str| matches!(host, "hooks.slack.com" | "hooks.gov-slack.com");
    if is_at(&url, known) && url.path().starts_with("/services/") {
        return Ok(url);
    }
    let reason = "Wrong Slack url. Should contain \"hooks.slack.com/services/\" or \"hooks.gov-slack.com/services/\"";
    Err(Refusal::status(400, reason))
}

fn chime(url: Uri) -> Result<Uri, Refusal> {
    if is_at(&url, |host| host == "hooks.chime.aws")
        && url.path().starts_with("/incomingwebhooks/")
        && url.query().is_some_and(|query| query.starts_with("token="))
    {
        return Ok(url);
    }
    let reason =
        "Wrong Chime url. Should contain \"hooks.chime.aws/incomingwebhooks/\" and \"?token=\"";
    Err(Refusal::status(400, reason))
}

fn teams(url: Uri) -> Result<Uri, Refusal> {
    const DOMAINS: [&str; 3] = ["webhook.office.com", "powerplatform.com", "logic.azure.com"];
    let known = |host: &str| {
        let inside = |domain: &&str| {
            host.strip_suffix(*domain)
                .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
        };
        DOMAINS.iter().any(inside)
    };
    if is_at(&url, known) {
        return Ok(url);
    }
    let reason = format!(
        "Wrong Microsoft Teams URL. Allowed domains: {}",
        DOMAINS.join(", ")
    );
    Err(Refusal::status(400, reason))
}

fn webhook(fields: &Map<String, Value>) -> Result<Webhook, Refusal> {
    let url = url(fields)?;
    let method = match fields.get("method") {
        None => "POST",
        Some(_) => text(fields, "method")?,
    };
    if !matches!(method, "POST" | "PUT" | "PATCH") {
        return Err(Refusal::bad(
            "Invalid method supplied. Only POST, PUT and PATCH are allowed",
        ));
    }
    let mut headers = BTreeMap::new();
    for (name, value) in fields
        .get("header_params")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        let value = value.as_str().unwrap_or_default();
        if HeaderName::from_bytes(name.as_bytes()).is_err() || HeaderValue::from_str(value).is_err()
        {
            return Err(Refusal::bad(format!(
                "header_params has a header that cannot be sent: {name:?}"
            )));
        }
        headers.insert(name.clone(), value.to_owned());
    }
    Ok(Webhook {
        url,
        headers,
        method: method.to_owned(),
    })
}

fn smtp(fields: &Map<String, Value>) -> Result<Smtp, Refusal> {
    let host = text(fields, "host")?;
    let is_host = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':');
    if host.is_empty() || !host.chars().all(is_host) {
        return Err(Refusal::bad(
            "host is not the name or the address of a server",
        ));
    }
    let port = fields.get("port").ok_or_else(|| absent("port"))?.as_u64();
    let port = port
        .and_then(|port| u16::try_from(port).ok())
        .filter(|port| *port > 0)
        .ok_or_else(|| Refusal::bad("port should be positive value"))?;
    let method = text(fields, "method")?;
    let (_, tls) = Tls::NAMES
        .into_iter()
        .find(|(name, _)| *name == method)
        .ok_or_else(|| Refusal::bad("method must be one of none, ssl, start_tls"))?;
    Ok(Smtp {
        host: host.to_owned(),
        port,
        tls,
        from: address(text(fields, "from_address")?)?,
    })
}

/// The addresses of `recipient_list`; `None` without the list.
fn recipients(fields: &Map<String, Value>) -> Result<Option<Vec<String>>, Refusal> {
    let Some(list) = fields.get("recipient_list").and_then(Value::as_array) else {
        return Ok(None);
    };
    let one = |entry: &Value| {
        let entry = entry
            .as_object()
            .ok_or_else(|| Refusal::bad("recipient_list holds objects with a recipient"))?;
        address(text(entry, "recipient")?)
    };
    list.iter().map(one).collect::<Result<_, _>>().map(Some)
}

fn groups(fields: &Map<String, Value>) -> Result<Vec<String>, Refusal> {
    let list = fields.get("email_group_id_list").and_then(Value::as_array);
    let one = |id: &Value| {
        let id = id
            .as_str()
            .ok_or_else(|| Refusal::bad("email_group_id_list holds ids"))?;
        Ok(id.to_owned())
    };
    list.into_iter().flatten().map(one).collect()
}

/// `text` as a mail address: only characters that need no quoting, so it cannot end a line or a command of SMTP.
fn address(text: &str) -> Result<String, Refusal> {
    let is_local = |c: char| c.is_ascii_alphanumeric() || "!#$%&'*+/=?^_`{|}~.-".contains(c);
    let is_domain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-');
    let fits = text.split_once('@').is_some_and(|(local, domain)| {
        !local.is_empty()
            && local.chars().all(is_local)
            && domain.contains('.')
            && domain.chars().all(is_domain)
            && domain.split('.').all(|label| !label.is_empty())
    });
    if fits {
        Ok(text.to_owned())
    } else {
        Err(Refusal::bad("Invalid email address"))
    }
}

#[cfg(test)]
mod tests;
