//! An `s3` repository (ADR 0069): a bucket, and a `base_path` in it, of Amazon S3 or a store that speaks its API
//! (`MinIO`, Ceph, Cloudflare R2, ...). Every request is signed with AWS Signature Version 4.
//! <https://docs.opensearch.org/3.10/tuning-your-cluster/availability-and-recovery/snapshots/snapshot-restore/#amazon-s3>

use std::{io, time::SystemTime};

use edgewit_core::{
    error::IndexError,
    snapshot::{
        Repository, repository_error,
        store::{Object, Store},
    },
};
use hyper::{Method, StatusCode};

use crate::http;

pub mod list;
pub mod sign;

pub use sign::Credentials;

/// Repository settings that would put a secret into the cluster state: credentials come from the environment.
const SECRET_SETTINGS: &[&str] = &["access_key", "secret_key", "session_token"];

/// Where an `s3` repository's objects are, and how it is reached.
#[derive(Debug, Clone)]
pub struct S3Store {
    bucket: String,
    /// The key prefix, without slashes at either end; empty for the bucket's root.
    base_path: String,
    region: String,
    /// `http` or `https`.
    scheme: String,
    /// `host[:port]` of the service.
    host: String,
    /// The bucket in the path (`host/bucket/key`), as `MinIO` needs, rather than in the host name.
    path_style: bool,
    credentials: Credentials,
}

impl S3Store {
    /// The store an `s3` repository's settings describe, signing with `credentials`.
    ///
    /// # Errors
    ///
    /// A `repository_exception` for a missing `bucket`, a secret among the settings, or no credentials.
    pub fn open(
        name: &str,
        repository: &Repository,
        credentials: Option<Credentials>,
    ) -> Result<Self, IndexError> {
        let setting = |key: &str| {
            repository
                .settings
                .get(key)
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        if let Some(secret) = SECRET_SETTINGS
            .iter()
            .find(|key| repository.settings.contains_key(**key))
        {
            return Err(repository_error(
                name,
                &format!(
                    "setting [{secret}] is insecure: credentials are not repository settings, set \
                     AWS_ACCESS_KEY_ID and AWS_SECRET_ACCESS_KEY on every node"
                ),
            ));
        }
        let bucket = setting("bucket");
        if bucket.is_empty() {
            return Err(repository_error(
                name,
                "No bucket defined for s3 repository",
            ));
        }
        let Some(credentials) = credentials else {
            return Err(repository_error(
                name,
                "no credentials for s3: set AWS_ACCESS_KEY_ID and AWS_SECRET_ACCESS_KEY on every node",
            ));
        };
        let region = Some(setting("region"))
            .filter(|region| !region.is_empty())
            .unwrap_or_else(|| "us-east-1".to_owned());
        let endpoint = setting("endpoint");
        let (scheme, host) = match endpoint.split_once("://") {
            Some((scheme, host)) => (scheme.to_owned(), host.trim_end_matches('/').to_owned()),
            None if endpoint.is_empty() => {
                ("https".to_owned(), format!("s3.{region}.amazonaws.com"))
            }
            None => (
                Some(setting("protocol"))
                    .filter(|protocol| !protocol.is_empty())
                    .unwrap_or_else(|| "https".to_owned()),
                endpoint.trim_end_matches('/').to_owned(),
            ),
        };
        if !matches!(scheme.as_str(), "http" | "https") {
            return Err(repository_error(
                name,
                &format!("unsupported protocol [{scheme}]: use http or https"),
            ));
        }
        Ok(Self {
            bucket,
            base_path: setting("base_path").trim_matches('/').to_owned(),
            region,
            scheme,
            host,
            path_style: setting("path_style_access") == "true",
            credentials,
        })
    }

    /// The object key of a store key: under `base_path`.
    fn object(&self, key: &str) -> String {
        match (self.base_path.is_empty(), key.is_empty()) {
            (true, _) => key.to_owned(),
            (false, true) => self.base_path.clone(),
            (false, false) => format!("{}/{key}", self.base_path),
        }
    }

    /// The store key of an object key; `None` for one outside `base_path`.
    fn key<'a>(&self, object: &'a str) -> Option<&'a str> {
        if self.base_path.is_empty() {
            Some(object)
        } else {
            object
                .strip_prefix(self.base_path.as_str())
                .and_then(|rest| rest.strip_prefix('/'))
        }
    }

    /// Sends a signed request for the object `object` (the bucket itself when `None`).
    fn send(
        &self,
        method: Method,
        object: Option<&str>,
        query: &[(String, String)],
        extra: &[(String, String)],
        body: Vec<u8>,
    ) -> io::Result<http::Reply> {
        let (host, mut path) = if self.path_style {
            (
                self.host.clone(),
                format!("/{}", sign::encode(&self.bucket, true)),
            )
        } else {
            (format!("{}.{}", self.bucket, self.host), String::new())
        };
        path.push('/');
        if let Some(object) = object {
            path.push_str(&sign::encode(object, false));
        }
        let payload_hash = sign::sha256_hex(&body);
        let amz_date = jiff::Timestamp::now()
            .strftime("%Y%m%dT%H%M%SZ")
            .to_string();
        let mut headers = vec![
            ("host".to_owned(), host.clone()),
            ("x-amz-content-sha256".to_owned(), payload_hash.clone()),
            ("x-amz-date".to_owned(), amz_date.clone()),
        ];
        if let Some(token) = &self.credentials.session_token {
            headers.push(("x-amz-security-token".to_owned(), token.clone()));
        }
        headers.extend_from_slice(extra);
        let authorization = sign::authorization(
            &self.credentials,
            &sign::Signed {
                method: method.as_str(),
                path: &path,
                query,
                headers: &headers,
                payload_hash: &payload_hash,
                amz_date: &amz_date,
                region: &self.region,
            },
        );
        headers.retain(|(name, _)| name != "host");
        headers.push(("authorization".to_owned(), authorization));
        let mut url = format!("{}://{host}{path}", self.scheme);
        if !query.is_empty() {
            url.push('?');
            url.push_str(&sign::canonical_query(query));
        }
        http::send(method, &url, &headers, body)
    }

    /// Every page of a `ListObjectsV2` of `prefix`, split at `/` when `delimited`.
    fn list_all(&self, prefix: &str, delimited: bool) -> io::Result<list::Page> {
        let mut all = list::Page::default();
        let mut token: Option<String> = None;
        loop {
            let mut query = vec![
                ("list-type".to_owned(), "2".to_owned()),
                ("prefix".to_owned(), prefix.to_owned()),
            ];
            if delimited {
                query.push(("delimiter".to_owned(), "/".to_owned()));
            }
            if let Some(token) = token.take() {
                query.push(("continuation-token".to_owned(), token));
            }
            let reply = ok(self.send(Method::GET, None, &query, &[], Vec::new())?)?;
            let page = list::parse(&String::from_utf8_lossy(&reply.body));
            all.objects.extend(page.objects);
            all.prefixes.extend(page.prefixes);
            match page.next {
                Some(next) => token = Some(next),
                None => return Ok(all),
            }
        }
    }

    /// The listing prefix of the store key `prefix`: everything under it.
    fn under(&self, prefix: &str) -> String {
        let object = self.object(prefix);
        if object.is_empty() {
            object
        } else {
            format!("{object}/")
        }
    }
}

impl Store for S3Store {
    fn location(&self) -> String {
        format!("s3://{}/{}", self.bucket, self.base_path)
    }

    fn read(&self, key: &str) -> io::Result<Option<Vec<u8>>> {
        let reply = self.send(Method::GET, Some(&self.object(key)), &[], &[], Vec::new())?;
        if reply.status == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        Ok(Some(ok(reply)?.body.to_vec()))
    }

    fn write(&self, key: &str, bytes: &[u8]) -> io::Result<()> {
        ok(self.send(
            Method::PUT,
            Some(&self.object(key)),
            &[],
            &[],
            bytes.to_vec(),
        )?)
        .map(|_| ())
    }

    fn touch(&self, key: &str) -> io::Result<bool> {
        // A copy onto itself, with its metadata replaced, renews `LastModified`.
        let object = self.object(key);
        let source = format!("/{}/{}", self.bucket, sign::encode(&object, false));
        let headers = [
            ("x-amz-copy-source".to_owned(), source),
            ("x-amz-metadata-directive".to_owned(), "REPLACE".to_owned()),
        ];
        let reply = self.send(Method::PUT, Some(&object), &[], &headers, Vec::new())?;
        if reply.status == StatusCode::NOT_FOUND {
            return Ok(false);
        }
        ok(reply).map(|_| true)
    }

    fn size(&self, key: &str) -> io::Result<Option<u64>> {
        let reply = self.send(Method::HEAD, Some(&self.object(key)), &[], &[], Vec::new())?;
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
            Some(&self.object(key)),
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
        let page = self.list_all(&self.under(prefix), false)?;
        let mut objects: Vec<Object> = page
            .objects
            .into_iter()
            .filter_map(|(object, size, modified)| {
                let key = self.key(&object)?.to_owned();
                let modified =
                    modified
                        .parse::<jiff::Timestamp>()
                        .map_or(SystemTime::UNIX_EPOCH, |at| {
                            let millis = u64::try_from(at.as_millisecond()).unwrap_or(0);
                            SystemTime::UNIX_EPOCH + std::time::Duration::from_millis(millis)
                        });
                Some(Object {
                    key,
                    size,
                    modified,
                })
            })
            .collect();
        objects.sort_by(|a, b| a.key.cmp(&b.key));
        Ok(objects)
    }

    fn children(&self, prefix: &str) -> io::Result<Vec<String>> {
        let under = self.under(prefix);
        let page = self.list_all(&under, true)?;
        let mut names: Vec<String> = page
            .prefixes
            .iter()
            .filter_map(|common| common.strip_prefix(under.as_str()))
            .map(|name| name.trim_end_matches('/').to_owned())
            .filter(|name| !name.is_empty())
            .collect();
        names.sort();
        Ok(names)
    }
}

/// `reply` when it is a success, else an error with its status and the start of its body.
fn ok(reply: http::Reply) -> io::Result<http::Reply> {
    if reply.status.is_success() {
        return Ok(reply);
    }
    let body = String::from_utf8_lossy(&reply.body);
    let start: String = body.chars().take(300).collect();
    Err(io::Error::other(format!(
        "s3 answered {}: {start}",
        reply.status
    )))
}

#[cfg(test)]
mod tests;
