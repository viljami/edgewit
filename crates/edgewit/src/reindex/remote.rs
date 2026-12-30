//! `source.remote` of `_reindex` (ADR 0136): reads the documents of another OpenSearch, or Elasticsearch 7 or later,
//! with one scroll. The node connects only to what `reindex.remote.allowlist` names, checked before and after the
//! name is resolved, and follows no redirect. The password and the headers are never logged, stored or answered.
//! <https://docs.opensearch.org/3.10/im-plugin/reindex-data/#reindex-from-a-remote-cluster>

mod connection;
mod scroll;

use std::{collections::HashMap, fmt, sync::Arc, time::Duration, time::Instant};

use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, Uri, header};
use edgewit_core::{
    bulk::{Action, Operation, Payload},
    catalog::glob_matches,
    error::IndexError,
    if_match::IfMatch,
    if_version::IfVersion,
    painless::Definition,
    progress::Progress,
    reindex::{Applied, Origin, Reindexed, Routing, scripted},
};
use serde_json::{Map, Value};
use tokio::runtime::Handle;

use crate::{
    config::{self, audit::Secret},
    forward::target::basic,
    params,
    security::audit::sink::tls::{self, Verify},
};
pub use scroll::Patience;
use scroll::{Page, Scroll};

/// OpenSearch's default for both timeouts.
const TIMEOUT: Duration = Duration::from_secs(30);

/// How often a remote that is busy or away is asked again, and how long the first pause lasts (ADR 0467).
pub const RETRIES: &str = "reindex.remote.retry.max_count";
pub const FIRST_PAUSE: &str = "reindex.remote.retry.initial_backoff";

/// Headers that say where a request goes and where it ends, which are not the user's to set.
const OURS: &[HeaderName] = &[
    header::HOST,
    header::CONTENT_LENGTH,
    header::TRANSFER_ENCODING,
    header::CONNECTION,
    header::UPGRADE,
];

/// The cluster a request names.
#[derive(Debug, Clone)]
pub struct Remote {
    https: bool,
    host: String,
    port: u16,
    /// What paths start with, such as `/search`; empty without one.
    prefix: String,
    username: Option<String>,
    password: Option<Secret>,
    /// The headers of every request, the login included; their values are marked sensitive.
    headers: HeaderMap,
    socket_timeout: Duration,
    connect_timeout: Duration,
}

/// A reindex that reads from a [`Remote`].
#[derive(Debug)]
pub struct Request {
    pub remote: Remote,
    pub indices: Vec<String>,
    /// `query` and `_source`, which the remote reads.
    pub search: Map<String, Value>,
    /// How long the remote keeps the scroll between two batches.
    pub scroll: String,
    /// Documents per batch.
    pub size: usize,
    pub max_docs: Option<u64>,
    pub proceed: bool,
    pub dest: String,
    pub create: bool,
    pub pipeline: Option<String>,
    pub routing: Routing,
    /// `dest.version_type`: who counts the versions of the copies.
    pub versions: IfVersion,
    /// What changes each document on its way (ADR 0486).
    pub script: Option<Definition>,
}

/// As OpenSearch describes the task: with the user, without the password and without the headers.
impl fmt::Display for Request {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let remote = &self.remote;
        write!(f, "reindex from [")?;
        if remote.https {
            write!(f, "scheme=https ")?;
        }
        write!(f, "host={} port={}", remote.host, remote.port)?;
        if !remote.prefix.is_empty() {
            write!(f, " pathPrefix={}", remote.prefix)?;
        }
        let query = self.search.get("query").map(Value::to_string);
        write!(f, " query={}", query.as_deref().unwrap_or(scroll::ALL))?;
        if let Some(username) = &remote.username {
            write!(f, " username={username}")?;
        }
        if remote.password.is_some() {
            write!(f, " password=<<>>")?;
        }
        write!(f, "][{}] to [{}]", self.indices.join(", "), self.dest)
    }
}

/// What a copy from a remote did.
#[derive(Debug, Default)]
pub struct Copied {
    pub done: Reindexed,
    /// The remote answered that its search timed out, so not every document was copied.
    timed_out: bool,
    /// The shards the remote could not search.
    failures: Vec<Value>,
    /// How often the remote was too busy and was asked again.
    retries: u64,
}

impl Copied {
    /// The response's status and body.
    #[must_use]
    pub fn respond(&self, progress: &Progress, started: Instant) -> (StatusCode, Value) {
        let (mut status, mut body) = super::respond(&self.done, progress, started);
        body["retries"]["search"] = self.retries.into();
        if self.timed_out {
            status = StatusCode::REQUEST_TIMEOUT;
            body["timed_out"] = true.into();
        }
        if !self.failures.is_empty() {
            status = StatusCode::INTERNAL_SERVER_ERROR;
            body["failures"] = self.failures.clone().into();
        }
        (status, body)
    }
}

/// The clusters this node may read from: `reindex.*` of its configuration.
#[derive(Debug, Default)]
pub struct Remotes {
    allowlist: Vec<String>,
    tls: Option<Arc<rustls::ClientConfig>>,
}

impl Remotes {
    /// The remotes `config` allows.
    ///
    /// # Errors
    ///
    /// A file of `reindex.ssl.certificate_authorities` cannot be read.
    pub fn new(config: &config::reindex::Reindex) -> Result<Self, String> {
        let allowlist = config.remote.allowlist.clone();
        if allowlist.is_empty() {
            return Ok(Self::default());
        }
        let authorities: Vec<tls::File<'_>> = config
            .ssl
            .certificate_authorities
            .iter()
            .map(|file| (file.as_path(), "reindex.ssl.certificate_authorities"))
            .collect();
        let tls = tls::config(&authorities, Verify::Full, None)?;
        Ok(Self {
            allowlist,
            tls: Some(Arc::new(tls)),
        })
    }

    /// Whether the allowlist names `address`, a `host:port`.
    fn allows(&self, address: &str) -> bool {
        self.allowlist
            .iter()
            .any(|pattern| glob_matches(pattern, address))
    }

    /// Copies what `request` finds, one batch at a time through `write`, which answers one [`Applied`] per operation.
    /// Keeps its counters in `progress` and stops before the next batch once it is cancelled. Blocking: `runtime`
    /// drives the connection.
    ///
    /// # Errors
    ///
    /// `illegal_argument_exception` for a host that is not allowed, a remote that cannot be reached or refuses, or an
    /// error of `write`.
    pub fn copy(
        &self,
        runtime: &Handle,
        (request, patience): (&Request, Patience),
        progress: &Progress,
        write: &mut dyn FnMut(Vec<Operation>) -> Result<Vec<Applied>, IndexError>,
    ) -> Result<Copied, IndexError> {
        let connection = runtime.block_on(self.connect(&request.remote))?;
        let mut scroll = Scroll::new(connection, request, progress, patience);
        let mut copied = Copied::default();
        let result = runtime
            .block_on(scroll.first())
            .and_then(|page| pages(runtime, &mut scroll, page, request, &mut copied, write));
        copied.retries = scroll.retries;
        runtime.block_on(scroll.close());
        result.map(|()| copied)
    }
}

/// Writes `page` and those after it.
fn pages(
    runtime: &Handle,
    scroll: &mut Scroll<'_>,
    mut page: Page,
    request: &Request,
    copied: &mut Copied,
    write: &mut dyn FnMut(Vec<Operation>) -> Result<Vec<Applied>, IndexError>,
) -> Result<(), IndexError> {
    let progress = scroll.progress;
    let most = request.max_docs.unwrap_or(u64::MAX);
    let mut left = most;
    loop {
        copied.timed_out = page.timed_out;
        copied.failures = page.failures;
        if copied.timed_out || !copied.failures.is_empty() {
            return Ok(());
        }
        copied.done.total = page.total.min(most);
        progress.set(copied.done.status());
        page.hits
            .truncate(usize::try_from(left).unwrap_or(usize::MAX));
        if progress.is_cancelled() {
            copied.done.cancelled = true;
            return Ok(());
        }
        if page.hits.is_empty() {
            return Ok(());
        }
        let batch = page.hits.len();
        left -= batch as u64;
        copied.done.batches += 1;
        let operations = page
            .hits
            .into_iter()
            .map(|hit| hit.operation(request))
            .collect::<Result<_, _>>()?;
        let (operations, noops) = scripted(request.script.as_ref(), operations)?;
        copied.done.noops += noops;
        let going = copied.done.add_batch(write(operations)?, request.proceed);
        progress.set(copied.done.status());
        if !going || left == 0 {
            return Ok(());
        }
        progress.pace().wait_after(batch);
        page = runtime.block_on(scroll.next())?;
    }
}

impl scroll::Hit {
    /// The write that copies this document.
    fn operation(self, request: &Request) -> Result<(Origin, Operation), IndexError> {
        let Some(source) = self.source else {
            return Err(IndexError::illegal_argument(format!(
                "[{}][{}] didn't store _source",
                self.index, self.id
            )));
        };
        let origin = Origin {
            index: self.index,
            routing: self.routing.clone(),
            version: self.version,
        };
        let operation = Operation {
            action: if request.create {
                Action::Create
            } else {
                Action::Index
            },
            index: request.dest.clone(),
            id: Some(self.id),
            routing: request.routing.of(self.routing),
            payload: Payload::Source(source.get().to_owned()),
            pipeline: request.pipeline.clone(),
            if_match: IfMatch::at(request.versions.of(self.version.unwrap_or_default())),
        };
        Ok((origin, operation))
    }
}

impl Remote {
    /// The remote that `source.remote` describes.
    ///
    /// # Errors
    ///
    /// `illegal_argument_exception` with OpenSearch's reason; it never holds the password or a header's value.
    pub fn parse(value: &Value) -> Result<Self, IndexError> {
        let mut fields = value
            .as_object()
            .cloned()
            .ok_or_else(|| IndexError::illegal_argument("[remote] must be an object"))?;
        let username = text(&mut fields, "username")?;
        let password = text(&mut fields, "password")?.map(Secret);
        let host = text(&mut fields, "host")?.ok_or_else(|| {
            IndexError::illegal_argument(
                "[host] must be specified to reindex from a remote cluster",
            )
        })?;
        let mut headers = headers(fields.remove("headers"))?;
        let socket_timeout = timeout(&mut fields, "socket_timeout")?;
        let connect_timeout = timeout(&mut fields, "connect_timeout")?;
        if !fields.is_empty() {
            let names: Vec<&str> = fields.keys().map(String::as_str).collect();
            return Err(IndexError::illegal_argument(format!(
                "Unsupported fields in [remote]: [{}]",
                names.join(",")
            )));
        }
        if let Some(username) = &username {
            let password = password.as_ref().ok_or_else(|| {
                IndexError::illegal_argument("[password] must be specified with [username]")
            })?;
            let login = basic(username, &password.0).ok_or_else(|| {
                IndexError::illegal_argument("[username] or [password] cannot be sent")
            })?;
            headers.insert(header::AUTHORIZATION, login);
        }
        let (https, host, port, prefix) = address(&host)?;
        Ok(Self {
            https,
            host,
            port,
            prefix,
            username,
            password,
            headers,
            socket_timeout,
            connect_timeout,
        })
    }

    /// `host:port`, as the allowlist names it.
    fn address(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }

    /// The host as the system resolves it: an IPv6 address without its brackets.
    fn bare_host(&self) -> &str {
        self.host.trim_start_matches('[').trim_end_matches(']')
    }

    /// `scheme://host:port`, as errors name it.
    fn url(&self) -> String {
        let scheme = if self.https { "https" } else { "http" };
        format!("{scheme}://{}", self.address())
    }
}

/// The parts of `[scheme]://[host]:[port](/[pathPrefix])?`: whether it is HTTPS, the host, the port and the prefix.
fn address(host: &str) -> Result<(bool, String, u16, String), IndexError> {
    if host.contains('@') {
        return Err(IndexError::illegal_argument(
            "[host] cannot hold a login: use [username] and [password]",
        ));
    }
    let parts = || {
        let uri: Uri = host.parse().ok()?;
        let https = match uri.scheme_str()? {
            "http" => false,
            "https" => true,
            _ => return None,
        };
        let prefix = uri.path().trim_end_matches('/').to_owned();
        let port = uri.port_u16()?;
        (uri.query().is_none()).then(|| {
            (
                https,
                uri.host().unwrap_or_default().to_owned(),
                port,
                prefix,
            )
        })
    };
    parts().ok_or_else(|| {
        IndexError::illegal_argument(format!(
            "[host] must be of the form [scheme]://[host]:[port](/[pathPrefix])? but was [{host}]"
        ))
    })
}

/// The string `name`, taken out of `fields`.
fn text(fields: &mut Map<String, Value>, name: &str) -> Result<Option<String>, IndexError> {
    match fields.remove(name) {
        None => Ok(None),
        Some(Value::String(text)) => Ok(Some(text)),
        // The value may be a password that is a number, so it is not echoed.
        Some(_) => Err(IndexError::illegal_argument(format!(
            "Expected [{name}] to be a string"
        ))),
    }
}

/// The time value `name`, taken out of `fields`.
fn timeout(fields: &mut Map<String, Value>, name: &str) -> Result<Duration, IndexError> {
    let Some(value) = text(fields, name)? else {
        return Ok(TIMEOUT);
    };
    let pairs = [(name.to_owned(), value.clone())];
    params::time_value(&pairs, name).map_err(|_| {
        IndexError::illegal_argument(format!(
            "failed to parse setting [{name}] with value [{value}] as a time value: unit is missing or unrecognized"
        ))
    })?;
    Ok(params::duration(&value).unwrap_or(TIMEOUT))
}

/// The headers a request asks for.
fn headers(value: Option<Value>) -> Result<HeaderMap, IndexError> {
    let unusable =
        || IndexError::illegal_argument("Expected [headers] to be an object containing strings");
    let Some(value) = value else {
        return Ok(HeaderMap::new());
    };
    let named: HashMap<String, String> = serde_json::from_value(value).map_err(|_| unusable())?;
    let mut headers = HeaderMap::new();
    for (name, value) in named {
        let refused =
            || IndexError::illegal_argument(format!("[headers] cannot hold the header [{name}]"));
        let key = HeaderName::try_from(&name).map_err(|_| refused())?;
        let mut value = HeaderValue::try_from(value).map_err(|_| refused())?;
        if OURS.contains(&key) {
            return Err(refused());
        }
        value.set_sensitive(true);
        headers.insert(key, value);
    }
    Ok(headers)
}

#[cfg(test)]
mod tests;
