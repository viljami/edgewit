//! Asks the servers of data sources: each request over a connection of its own, to an address that was checked, without
//! following redirects.

use std::{
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use axum::{
    body::Bytes,
    http::{HeaderMap, HeaderName, HeaderValue, Method, Uri, header},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use edgewit_core::id;
use edgewit_datasource::{
    Fault,
    source::{Login, Part, Source},
};
use edgewit_objectstore::s3::Credentials;
use edgewit_security::Subject;
use http_body_util::{BodyExt as _, Limited};
use tokio::time::timeout;

use super::{DENIED, ENABLED, check, store};
use crate::{
    cluster_settings::Store,
    config::datasources::Datasources,
    ml::settings::listed,
    node::Node,
    notifications::connect::{Connector, Failure, Stream},
    outbound::{aws::signature, exchange},
    security::restrictions::Reader,
};

/// How long a server has to take a connection, and for its answer.
const CONNECTION: Duration = Duration::from_secs(30);
const PATIENCE: Duration = Duration::from_secs(60);

/// The most bytes of an answer.
const MAX_ANSWER: usize = 32 * 1024 * 1024;

/// What Prometheus is called among the services of AWS.
const SERVICE: &str = "aps";

/// What asking data sources needs of the node.
#[derive(Debug, Default)]
pub struct Sources {
    /// Held while the file is read and replaced.
    pub(super) file: Mutex<()>,
    ca_file: Option<PathBuf>,
    /// The connector for the deny list that it was made for.
    connector: Mutex<Option<(String, Arc<Connector>)>>,
}

/// A request to a server: below the address of a part, with its parameters.
pub(crate) struct Call<'a> {
    pub method: Method,
    pub part: Part,
    pub path: &'a str,
    /// What is sent, and what type it has.
    pub body: Option<(&'static str, Bytes)>,
}

impl<'a> Call<'a> {
    /// A `GET` of `path` of the server that answers queries.
    pub fn get(path: &'a str) -> Self {
        Self {
            method: Method::GET,
            part: Part::Queries,
            path,
            body: None,
        }
    }
}

/// Where `address` leads.
fn parsed(address: &str) -> Result<Uri, Fault> {
    let wrong = |why: &str| Fault::bad(format!("Invalid URI in prometheus properties: {why}"));
    let uri: Uri = address.parse().map_err(|_| wrong(address))?;
    let is_web = matches!(uri.scheme_str(), Some("http" | "https"));
    if !is_web || uri.host().is_none_or(str::is_empty) {
        return Err(wrong(address));
    }
    if uri
        .authority()
        .is_some_and(|whole| whole.as_str().contains('@'))
    {
        return Err(wrong("it must not contain user information"));
    }
    Ok(uri)
}

fn denied() -> Fault {
    Fault::bad(format!(
        "Disallowed hostname in the uri. Validate with {DENIED} config"
    ))
}

impl Sources {
    /// What `config` describes.
    ///
    /// # Errors
    ///
    /// The authorities of `ca_file` cannot be read.
    pub fn new(config: &Datasources) -> Result<Self, String> {
        Connector::of("datasources", &[], config.ca_file.as_ref())?;
        Ok(Self {
            ca_file: config.ca_file.clone(),
            ..Self::default()
        })
    }

    /// What opens connections, except to what the deny list in effect names.
    fn connector(&self, node: &Node) -> Result<Arc<Connector>, Fault> {
        let list = node.settings.value(DENIED);
        let mut kept = self
            .connector
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some((of, connector)) = kept.as_ref()
            && *of == list
        {
            return Ok(Arc::clone(connector));
        }
        let hosts = serde_json::from_str(&list).unwrap_or_else(|_| listed(&list.clone().into()));
        let made = Connector::of("datasources", &hosts, self.ca_file.as_ref());
        let made = Arc::new(made.map_err(Fault::of_server)?);
        *kept = Some((list, Arc::clone(&made)));
        Ok(made)
    }

    /// Checks that the servers of `source` are known to the network and may be asked, without asking them.
    ///
    /// # Errors
    ///
    /// 400 for one that is not.
    pub(super) async fn reach(&self, node: &Node, source: &Source) -> Result<(), Fault> {
        let connector = self.connector(node)?;
        for address in source.addresses() {
            let uri = parsed(address)?;
            let host = uri.host().unwrap_or_default();
            let found = connector.find(host, 0, CONNECTION).await;
            found.map_err(|failure| match failure {
                Failure::Denied(_) => denied(),
                failure => Fault::bad(format!(
                    "Invalid URI in prometheus properties: {}",
                    failure.why()
                )),
            })?;
        }
        Ok(())
    }

    /// What the server of `source` answers to `call`: a status and a body.
    ///
    /// # Errors
    ///
    /// It may not be asked, or there is no answer.
    pub(crate) async fn ask(
        &self,
        node: &Node,
        source: &Source,
        call: Call<'_>,
    ) -> Result<(u16, Bytes), Fault> {
        let uri = parsed(&(source.address(call.part) + call.path))?;
        let (kind, body) = call.body.unzip();
        let body = body.unwrap_or_default();
        let headers = headers(source.login(call.part), &call.method, &uri, kind, &body)?;
        let connector = self.connector(node)?;
        let sent = async {
            let https = uri.scheme_str() == Some("https");
            let name = uri.host().unwrap_or_default();
            let port = uri.port_u16().unwrap_or(if https { 443 } else { 80 });
            let opened = connector.open_within(name, port, CONNECTION, true).await;
            let opened = opened.map_err(|failure| match failure {
                Failure::Denied(_) => denied(),
                failure => unanswered(&failure.why()),
            })?;
            let stream: Box<dyn Stream> = if https {
                let encrypted = connector.encrypt(name, opened).await;
                Box::new(encrypted.map_err(|why| unanswered(&why))?)
            } else {
                Box::new(opened)
            };
            let answer = exchange(stream, &uri, call.method, headers, body).await;
            let answer = answer.map_err(|why| unanswered(&why))?;
            let status = answer.status().as_u16();
            let body = Limited::new(answer.into_body(), MAX_ANSWER).collect().await;
            let body = body.map_err(|err| unanswered(&err.to_string()))?;
            Ok((status, body.to_bytes()))
        };
        let late = || format!("no answer within {} seconds", PATIENCE.as_secs());
        let answered = timeout(PATIENCE, sent).await;
        answered.unwrap_or_else(|_| Err(unanswered(&late())))
    }
}

fn unanswered(why: &str) -> Fault {
    Fault::of_server(format!("Error while sending request to Prometheus: {why}"))
}

/// The headers of a request to `uri`, which shows who asks.
fn headers(
    login: Option<Login<'_>>,
    method: &Method,
    uri: &Uri,
    kind: Option<&'static str>,
    body: &[u8],
) -> Result<HeaderMap, Fault> {
    let agent = concat!("Edgewit/", env!("CARGO_PKG_VERSION"));
    let mut headers = HeaderMap::from_iter([(header::USER_AGENT, HeaderValue::from_static(agent))]);
    if let Some(kind) = kind {
        headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(kind));
    }
    let signed = match login {
        None => Vec::new(),
        Some(Login::Basic { name, password }) => {
            let both = STANDARD.encode(format!("{name}:{password}"));
            vec![("authorization".to_owned(), format!("Basic {both}"))]
        }
        Some(Login::Aws {
            region,
            access_key,
            secret_key,
        }) => {
            let credentials = Credentials {
                access_key: access_key.to_owned(),
                secret_key: secret_key.to_owned(),
                session_token: None,
            };
            signature((SERVICE, region), &credentials, method, uri, body, &[])
                .map_err(|why| unanswered(&why))?
        }
    };
    for (name, value) in signed {
        // The value can be a credential, so it is not named.
        let wrong = || unanswered(&format!("the header '{name}' cannot be sent"));
        let key = HeaderName::try_from(name.as_str()).map_err(|_| wrong())?;
        let mut value = HeaderValue::try_from(value.as_str()).map_err(|_| wrong())?;
        value.set_sensitive(true);
        headers.insert(key, value);
    }
    Ok(headers)
}

/// The data source `name`, which `reader` may ask; `None` when there is none.
///
/// # Errors
///
/// It is turned off or for others, or the file cannot be read.
pub(crate) fn find(node: &Node, reader: &Reader, name: &str) -> Result<Option<Source>, Fault> {
    if check(node, "").is_err() {
        return Ok(None);
    }
    let mut stored =
        store::load(&node.data_dir).map_err(|err| Fault::of_server(err.to_string()))?;
    let Some(source) = stored.sources.remove(name) else {
        return Ok(None);
    };
    let roles = reader.subject().map(Subject::roles);
    let roles = roles.map(|roles| roles.iter().cloned().collect::<Vec<String>>());
    source.admit(roles.as_deref())?;
    Ok(Some(source))
}

/// Which names of a query are metrics of data sources, for whoever checks the rights on the indices that it reads.
#[derive(Debug)]
pub struct Names {
    settings: Arc<Store>,
    data_dir: PathBuf,
}

impl Names {
    #[must_use]
    pub fn of(node: &Node) -> Self {
        Self {
            settings: Arc::clone(&node.settings),
            data_dir: node.data_dir.clone(),
        }
    }

    /// Whether `index` is a metric.
    #[must_use]
    pub fn have(&self, index: &str) -> bool {
        let Some((name, _)) = index.split_once('.') else {
            return false;
        };
        !index.contains(',')
            && self.settings.is_on(ENABLED)
            && store::load(&self.data_dir).is_ok_and(|stored| stored.sources.contains_key(name))
    }
}

/// A new name of a query or a session.
pub(crate) fn new_id() -> Result<String, Fault> {
    id::uuid().map_err(|err| Fault::of_server(err.to_string()))
}
