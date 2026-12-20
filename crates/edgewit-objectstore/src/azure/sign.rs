//! Azure Storage's Shared Key authorization for the Blob service (ADR 0070): the `Authorization` header a request
//! carries, an HMAC-SHA256 of its method, standard headers, `x-ms-*` headers and resource with the account key.
//! <https://learn.microsoft.com/rest/api/storageservices/authorize-with-shared-key>

use std::fmt::Write as _;

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use ring::hmac;

/// A storage account and its key. `Debug` never shows the key.
#[derive(Clone, PartialEq, Eq)]
pub struct Credentials {
    pub account: String,
    /// The account key, base64 as the portal shows it.
    pub key: String,
}

impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Credentials")
            .field("account", &self.account)
            .finish_non_exhaustive()
    }
}

/// What a signature covers.
#[derive(Debug, Clone)]
pub struct Signed<'a> {
    pub method: &'a str,
    /// The path as sent, already encoded.
    pub path: &'a str,
    /// The query parameters, not encoded.
    pub query: &'a [(String, String)],
    /// Every header sent, with lower-case names.
    pub headers: &'a [(String, String)],
}

/// The standard headers of the string to sign, in its order.
const HEADERS: &[&str] = &[
    "content-encoding",
    "content-language",
    "content-length",
    "content-md5",
    "content-type",
    "date",
    "if-modified-since",
    "if-match",
    "if-none-match",
    "if-unmodified-since",
    "range",
];

/// The `Authorization` header value for `request`.
///
/// # Errors
///
/// The key is not base64.
pub fn authorization(credentials: &Credentials, request: &Signed<'_>) -> Result<String, String> {
    let key = BASE64
        .decode(credentials.key.trim())
        .map_err(|_| "the storage account key is not base64".to_owned())?;
    let signature = BASE64.encode(
        hmac::sign(
            &hmac::Key::new(hmac::HMAC_SHA256, &key),
            string_to_sign(&credentials.account, request).as_bytes(),
        )
        .as_ref(),
    );
    Ok(format!("SharedKey {}:{signature}", credentials.account))
}

/// The string the signature is the HMAC of.
#[must_use]
pub fn string_to_sign(account: &str, request: &Signed<'_>) -> String {
    let header = |name: &str| {
        request
            .headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map_or("", |(_, value)| value.as_str())
    };
    let mut out = format!("{}\n", request.method);
    for name in HEADERS {
        let value = header(name);
        // From version 2015-02-21 a zero length is signed as an empty string.
        let value = if *name == "content-length" && value == "0" {
            ""
        } else {
            value
        };
        out.push_str(value);
        out.push('\n');
    }
    let mut ms: Vec<(String, String)> = request
        .headers
        .iter()
        .filter(|(name, _)| name.to_ascii_lowercase().starts_with("x-ms-"))
        .map(|(name, value)| {
            (
                name.to_ascii_lowercase(),
                value.split_whitespace().collect::<Vec<_>>().join(" "),
            )
        })
        .collect();
    ms.sort();
    for (name, value) in ms {
        let _ = writeln!(out, "{name}:{value}");
    }
    let _ = write!(out, "/{account}{}", request.path);
    let mut query: Vec<(String, String)> = request
        .query
        .iter()
        .map(|(name, value)| (name.to_ascii_lowercase(), value.clone()))
        .collect();
    query.sort();
    let mut names: Vec<&str> = query.iter().map(|(name, _)| name.as_str()).collect();
    names.dedup();
    for name in names {
        let values: Vec<&str> = query
            .iter()
            .filter(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
            .collect();
        let _ = write!(out, "\n{name}:{}", values.join(","));
    }
    out
}

#[cfg(test)]
mod tests;
