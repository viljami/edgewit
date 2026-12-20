//! A `gcs` repository (ADR 0071): a bucket, and a `base_path` in it, of Google Cloud Storage, through its JSON API.
//! Every request carries an access token of the service account in `GOOGLE_APPLICATION_CREDENTIALS`.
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
use serde_json::Value;

use crate::{
    base::{BasePath, children, refuse_secrets, setting},
    http::{self, ok},
    s3::sign::{canonical_query, encode},
};

pub mod token;

pub use token::Credentials;

/// Repository settings that would put a secret into the cluster state: credentials come from the environment.
const SECRET_SETTINGS: &[&str] = &["credentials_file", "private_key"];

/// Where the credentials come from.
const VARIABLE: &str = "GOOGLE_APPLICATION_CREDENTIALS";

/// The Cloud Storage endpoint when the settings name none.
const ENDPOINT: &str = "https://storage.googleapis.com";

/// A listed object: its name, size and `updated` time.
type Listed = (String, u64, String);

/// Where a `gcs` repository's objects are, and how they are reached.
#[derive(Debug, Clone)]
pub struct GcsStore {
    bucket: String,
    base: BasePath,
    /// `scheme://host[:port]` of the service.
    endpoint: String,
    credentials: Credentials,
}

impl GcsStore {
    /// The store a `gcs` repository's settings describe, with the token of `credentials`.
    ///
    /// # Errors
    ///
    /// A `repository_exception` for no `bucket`, a secret among the settings, no credentials, or an endpoint that is
    /// no URL.
    pub fn open(
        name: &str,
        repository: &Repository,
        credentials: Option<Credentials>,
    ) -> Result<Self, IndexError> {
        let setting = |key: &str| setting(repository, key);
        refuse_secrets(name, repository, SECRET_SETTINGS, VARIABLE)?;
        let bucket = setting("bucket");
        if bucket.is_empty() {
            return Err(repository_error(
                name,
                "Setting [bucket] is empty for repository",
            ));
        }
        let Some(credentials) = credentials else {
            return Err(repository_error(
                name,
                &format!(
                    "no credentials for gcs: set {VARIABLE} to a service account key file on every node"
                ),
            ));
        };
        let endpoint = Some(setting("endpoint"))
            .filter(|endpoint| !endpoint.is_empty())
            .unwrap_or_else(|| ENDPOINT.to_owned());
        if !endpoint.starts_with("http://") && !endpoint.starts_with("https://") {
            return Err(repository_error(
                name,
                &format!("endpoint [{endpoint}] is not an http or https URL"),
            ));
        }
        Ok(Self {
            bucket,
            base: BasePath::new(&setting("base_path")),
            endpoint: endpoint.trim_end_matches('/').to_owned(),
            credentials,
        })
    }

    /// The URL of the object `name` (the bucket's objects when `None`), under `api` (`storage` or `upload/storage`).
    fn url(&self, api: &str, name: Option<&str>, query: &[(String, String)]) -> String {
        let mut url = format!(
            "{}/{api}/v1/b/{}/o",
            self.endpoint,
            encode(&self.bucket, true)
        );
        if let Some(name) = name {
            url.push('/');
            url.push_str(&encode(name, true));
        }
        if !query.is_empty() {
            url.push('?');
            url.push_str(&canonical_query(query));
        }
        url
    }

    /// Sends `method url` with the access token.
    fn send(
        &self,
        method: Method,
        url: &str,
        extra: &[(String, String)],
        body: Vec<u8>,
    ) -> io::Result<http::Reply> {
        let mut headers = vec![(
            "authorization".to_owned(),
            format!("Bearer {}", self.credentials.token()?),
        )];
        if matches!(method, Method::POST | Method::PATCH) {
            headers.push(("content-length".to_owned(), body.len().to_string()));
        }
        headers.extend_from_slice(extra);
        http::send(method, url, &headers, body)
    }

    /// The object `key`'s metadata; `None` when there is no such object.
    fn metadata(&self, key: &str) -> io::Result<Option<Value>> {
        let url = self.url("storage", Some(&self.base.name(key)), &[]);
        let reply = self.send(Method::GET, &url, &[], Vec::new())?;
        if reply.status == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        serde_json::from_slice(&ok(reply)?.body)
            .map(Some)
            .map_err(io::Error::other)
    }

    /// Every page of a listing of `prefix`, split at `/` when `delimited`: the objects and the prefixes.
    fn list_all(&self, prefix: &str, delimited: bool) -> io::Result<(Vec<Listed>, Vec<String>)> {
        let (mut objects, mut prefixes) = (Vec::new(), Vec::new());
        let mut page: Option<String> = None;
        loop {
            let mut query = vec![("prefix".to_owned(), prefix.to_owned())];
            if delimited {
                query.push(("delimiter".to_owned(), "/".to_owned()));
            }
            if let Some(page) = page.take() {
                query.push(("pageToken".to_owned(), page));
            }
            let reply = self.send(
                Method::GET,
                &self.url("storage", None, &query),
                &[],
                Vec::new(),
            )?;
            let listing: Value =
                serde_json::from_slice(&ok(reply)?.body).map_err(io::Error::other)?;
            for item in listing["items"].as_array().into_iter().flatten() {
                objects.push((
                    item["name"].as_str().unwrap_or_default().to_owned(),
                    size(item),
                    item["updated"].as_str().unwrap_or_default().to_owned(),
                ));
            }
            prefixes.extend(
                listing["prefixes"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_owned),
            );
            match listing["nextPageToken"]
                .as_str()
                .filter(|next| !next.is_empty())
            {
                Some(next) => page = Some(next.to_owned()),
                None => return Ok((objects, prefixes)),
            }
        }
    }
}

/// An object resource's `size`, which the JSON API sends as a string.
fn size(object: &Value) -> u64 {
    match &object["size"] {
        Value::String(size) => size.parse().unwrap_or(0),
        size => size.as_u64().unwrap_or(0),
    }
}

impl Store for GcsStore {
    fn location(&self) -> String {
        format!("gs://{}/{}", self.bucket, self.base.as_str())
    }

    fn read(&self, key: &str) -> io::Result<Option<Vec<u8>>> {
        let query = [("alt".to_owned(), "media".to_owned())];
        let url = self.url("storage", Some(&self.base.name(key)), &query);
        let reply = self.send(Method::GET, &url, &[], Vec::new())?;
        if reply.status == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        Ok(Some(ok(reply)?.body.to_vec()))
    }

    fn write(&self, key: &str, bytes: &[u8]) -> io::Result<()> {
        let query = [
            ("name".to_owned(), self.base.name(key)),
            ("uploadType".to_owned(), "media".to_owned()),
        ];
        let headers = [(
            "content-type".to_owned(),
            "application/octet-stream".to_owned(),
        )];
        let url = self.url("upload/storage", None, &query);
        ok(self.send(Method::POST, &url, &headers, bytes.to_vec())?).map(|_| ())
    }

    fn touch(&self, key: &str) -> io::Result<bool> {
        // Changing an object's metadata renews its `updated` time.
        let url = self.url("storage", Some(&self.base.name(key)), &[]);
        let body = serde_json::json!({"metadata": {"edgewit-touched": jiff::Timestamp::now().to_string()}});
        let headers = [("content-type".to_owned(), "application/json".to_owned())];
        let reply = self.send(Method::PATCH, &url, &headers, body.to_string().into_bytes())?;
        if reply.status == StatusCode::NOT_FOUND {
            return Ok(false);
        }
        ok(reply).map(|_| true)
    }

    fn size(&self, key: &str) -> io::Result<Option<u64>> {
        Ok(self.metadata(key)?.as_ref().map(size))
    }

    fn remove(&self, key: &str) -> io::Result<()> {
        let url = self.url("storage", Some(&self.base.name(key)), &[]);
        let reply = self.send(Method::DELETE, &url, &[], Vec::new())?;
        if reply.status == StatusCode::NOT_FOUND {
            return Ok(());
        }
        ok(reply).map(|_| ())
    }

    fn list(&self, prefix: &str) -> io::Result<Vec<Object>> {
        let (objects, _) = self.list_all(&self.base.under(prefix), false)?;
        Ok(self.base.objects(objects, |updated| updated.parse().ok()))
    }

    fn children(&self, prefix: &str) -> io::Result<Vec<String>> {
        let under = self.base.under(prefix);
        let (_, prefixes) = self.list_all(&under, true)?;
        Ok(children(&under, &prefixes))
    }
}

#[cfg(test)]
mod tests;
