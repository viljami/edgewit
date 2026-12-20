//! An `azure` repository (ADR 0070): a container, and a `base_path` in it, of an Azure Storage account's Blob service
//! or a store that speaks its API (Azurite). Every request is signed with the account's Shared Key.
//! <https://docs.opensearch.org/3.10/tuning-your-cluster/availability-and-recovery/snapshots/snapshot-restore/>

use std::io;

use edgewit_core::{
    error::IndexError,
    snapshot::{
        Repository, repository_error,
        store::{Object, Store},
    },
};
use hyper::{Method, StatusCode};

use crate::{
    base::{BasePath, children, refuse_secrets, setting},
    http::{self, ok},
    s3::sign::encode,
    xml::{element, elements, unescape},
};

pub mod sign;

pub use sign::Credentials;

/// A listed blob: its name, size and `Last-Modified`.
type Blob = (String, u64, String);

/// The Blob service version the requests speak.
const VERSION: &str = "2021-08-06";

/// The container OpenSearch uses when the settings name none.
const DEFAULT_CONTAINER: &str = "opensearch-snapshots";

/// Repository settings that would put a secret into the cluster state: credentials come from the environment.
const SECRET_SETTINGS: &[&str] = &["account", "key", "sas_token"];

/// Where the credentials come from.
const VARIABLES: &str = "AZURE_STORAGE_ACCOUNT and AZURE_STORAGE_KEY";

/// The format of the dates the Blob service sends and expects.
const HTTP_DATE: &str = "%a, %d %b %Y %H:%M:%S GMT";

/// Where an `azure` repository's blobs are, and how they are reached.
#[derive(Debug, Clone)]
pub struct AzureStore {
    container: String,
    base: BasePath,
    /// `scheme://host[:port]` of the service.
    origin: String,
    /// The path before the container: empty on Azure, `/<account>` on Azurite.
    root: String,
    credentials: Credentials,
}

impl AzureStore {
    /// The store an `azure` repository's settings describe, signing with `credentials`.
    ///
    /// # Errors
    ///
    /// A `repository_exception` for a secret among the settings, no credentials, or an endpoint that is no URL.
    pub fn open(
        name: &str,
        repository: &Repository,
        credentials: Option<Credentials>,
    ) -> Result<Self, IndexError> {
        let setting = |key: &str| setting(repository, key);
        refuse_secrets(name, repository, SECRET_SETTINGS, VARIABLES)?;
        let Some(credentials) = credentials else {
            return Err(repository_error(
                name,
                &format!("no credentials for azure: set {VARIABLES} on every node"),
            ));
        };
        let endpoint = setting("endpoint");
        let (origin, root) = if endpoint.is_empty() {
            let suffix = Some(setting("endpoint_suffix"))
                .filter(|suffix| !suffix.is_empty())
                .unwrap_or_else(|| "core.windows.net".to_owned());
            (
                format!("https://{}.blob.{suffix}", credentials.account),
                String::new(),
            )
        } else {
            let Some((scheme, rest)) = endpoint
                .split_once("://")
                .filter(|(scheme, _)| matches!(*scheme, "http" | "https"))
            else {
                return Err(repository_error(
                    name,
                    &format!("endpoint [{endpoint}] is not an http or https URL"),
                ));
            };
            let rest = rest.trim_end_matches('/');
            let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
            let root = if path.is_empty() {
                String::new()
            } else {
                format!("/{path}")
            };
            (format!("{scheme}://{host}"), root)
        };
        Ok(Self {
            container: Some(setting("container"))
                .filter(|container| !container.is_empty())
                .unwrap_or_else(|| DEFAULT_CONTAINER.to_owned()),
            base: BasePath::new(&setting("base_path")),
            origin,
            root,
            credentials,
        })
    }

    /// Sends a signed request for the blob `blob` (the container itself when `None`).
    fn send(
        &self,
        method: Method,
        blob: Option<&str>,
        query: &[(String, String)],
        extra: &[(String, String)],
        body: Vec<u8>,
    ) -> io::Result<http::Reply> {
        let mut path = format!("{}/{}", self.root, encode(&self.container, true));
        if let Some(blob) = blob {
            path.push('/');
            path.push_str(&encode(blob, false));
        }
        let date = jiff::Timestamp::now().strftime(HTTP_DATE).to_string();
        let mut headers = vec![
            ("x-ms-date".to_owned(), date),
            ("x-ms-version".to_owned(), VERSION.to_owned()),
        ];
        if method == Method::PUT {
            headers.push(("content-length".to_owned(), body.len().to_string()));
        }
        headers.extend_from_slice(extra);
        let authorization = sign::authorization(
            &self.credentials,
            &sign::Signed {
                method: method.as_str(),
                path: &path,
                query,
                headers: &headers,
            },
        )
        .map_err(io::Error::other)?;
        headers.push(("authorization".to_owned(), authorization));
        let mut url = format!("{}{path}", self.origin);
        if !query.is_empty() {
            url.push('?');
            url.push_str(&crate::s3::sign::canonical_query(query));
        }
        http::send(method, &url, &headers, body)
    }

    /// Every page of a listing of `prefix`, split at `/` when `delimited`: the blobs (name, size, last change) and
    /// the prefixes.
    fn list_all(&self, prefix: &str, delimited: bool) -> io::Result<(Vec<Blob>, Vec<String>)> {
        let (mut blobs, mut prefixes) = (Vec::new(), Vec::new());
        let mut marker: Option<String> = None;
        loop {
            let mut query = vec![
                ("restype".to_owned(), "container".to_owned()),
                ("comp".to_owned(), "list".to_owned()),
                ("prefix".to_owned(), prefix.to_owned()),
            ];
            if delimited {
                query.push(("delimiter".to_owned(), "/".to_owned()));
            }
            if let Some(marker) = marker.take() {
                query.push(("marker".to_owned(), marker));
            }
            let reply = self.send(Method::GET, None, &query, &[], Vec::new())?;
            if reply.status == StatusCode::NOT_FOUND {
                return Ok((blobs, prefixes));
            }
            let xml = String::from_utf8_lossy(&ok(reply)?.body).into_owned();
            for blob in elements(&xml, "Blob") {
                let name = element(blob, "Name").map(unescape).unwrap_or_default();
                let size = element(blob, "Content-Length")
                    .and_then(|size| size.trim().parse().ok())
                    .unwrap_or(0);
                let modified = element(blob, "Last-Modified")
                    .unwrap_or_default()
                    .to_owned();
                blobs.push((name, size, modified));
            }
            for found in elements(&xml, "BlobPrefix") {
                if let Some(name) = element(found, "Name") {
                    prefixes.push(unescape(name));
                }
            }
            match element(&xml, "NextMarker")
                .map(str::trim)
                .filter(|next| !next.is_empty())
            {
                Some(next) => marker = Some(unescape(next)),
                None => return Ok((blobs, prefixes)),
            }
        }
    }
}

impl Store for AzureStore {
    fn location(&self) -> String {
        format!("azure://{}/{}", self.container, self.base.as_str())
    }

    fn read(&self, key: &str) -> io::Result<Option<Vec<u8>>> {
        let reply = self.send(
            Method::GET,
            Some(&self.base.name(key)),
            &[],
            &[],
            Vec::new(),
        )?;
        if reply.status == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        Ok(Some(ok(reply)?.body.to_vec()))
    }

    fn write(&self, key: &str, bytes: &[u8]) -> io::Result<()> {
        let headers = [("x-ms-blob-type".to_owned(), "BlockBlob".to_owned())];
        ok(self.send(
            Method::PUT,
            Some(&self.base.name(key)),
            &[],
            &headers,
            bytes.to_vec(),
        )?)
        .map(|_| ())
    }

    fn touch(&self, key: &str) -> io::Result<bool> {
        // Setting a blob's metadata renews its `Last-Modified`.
        let query = [("comp".to_owned(), "metadata".to_owned())];
        let headers = [("x-ms-meta-edgewit".to_owned(), "touched".to_owned())];
        let reply = self.send(
            Method::PUT,
            Some(&self.base.name(key)),
            &query,
            &headers,
            Vec::new(),
        )?;
        if reply.status == StatusCode::NOT_FOUND {
            return Ok(false);
        }
        ok(reply).map(|_| true)
    }

    fn size(&self, key: &str) -> io::Result<Option<u64>> {
        let reply = self.send(
            Method::HEAD,
            Some(&self.base.name(key)),
            &[],
            &[],
            Vec::new(),
        )?;
        if reply.status == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        let reply = ok(reply)?;
        Ok(reply
            .headers
            .get(hyper::header::CONTENT_LENGTH)
            .and_then(|length| length.to_str().ok()?.parse().ok())
            .or(Some(0)))
    }

    fn remove(&self, key: &str) -> io::Result<()> {
        let reply = self.send(
            Method::DELETE,
            Some(&self.base.name(key)),
            &[],
            &[],
            Vec::new(),
        )?;
        if reply.status == StatusCode::NOT_FOUND {
            return Ok(());
        }
        ok(reply).map(|_| ())
    }

    fn list(&self, prefix: &str) -> io::Result<Vec<Object>> {
        let (blobs, _) = self.list_all(&self.base.under(prefix), false)?;
        Ok(self.base.objects(blobs, |modified| {
            jiff::fmt::strtime::parse(HTTP_DATE, modified)
                .and_then(|parsed| parsed.to_timestamp())
                .ok()
        }))
    }

    fn children(&self, prefix: &str) -> io::Result<Vec<String>> {
        let under = self.base.under(prefix);
        let (_, prefixes) = self.list_all(&under, true)?;
        Ok(children(&under, &prefixes))
    }
}

#[cfg(test)]
mod tests;
