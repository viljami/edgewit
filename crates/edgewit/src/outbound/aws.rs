//! Signs requests to services of AWS (ADR 0340).

use axum::http::{Method, Uri};
use edgewit_core::{aggs::zone::Zone, java_time::Pattern};
use edgewit_objectstore::s3::{
    Credentials,
    sign::{Signed, authorization_for, encode, sha256_hex},
};

use super::host;
use crate::{cluster::route::percent_decode, security::audit::now_millis};

/// How signatures write the time.
const DATE: &str = "yyyyMMdd'T'HHmmss'Z'";

/// The headers that show the service `service` in the region `region` that who has `credentials` sends `body` to `url` now,
/// with `more` headers that they cover.
///
/// # Errors
///
/// `url` has no host.
pub fn signature(
    (service, region): (&str, &str),
    credentials: &Credentials,
    method: &Method,
    url: &Uri,
    body: &[u8],
    more: &[(&str, &str)],
) -> Result<Vec<(String, String)>, String> {
    let date = Pattern::new(DATE)
        .map(|pattern| pattern.format(now_millis(), &Zone::UTC))
        .unwrap_or_default();
    let payload_hash = sha256_hex(body);
    let mut signed = vec![
        ("host".to_owned(), host(url)?),
        ("x-amz-content-sha256".to_owned(), payload_hash.clone()),
        ("x-amz-date".to_owned(), date.clone()),
    ];
    if let Some(token) = &credentials.session_token {
        signed.push(("x-amz-security-token".to_owned(), token.clone()));
    }
    signed.extend(
        more.iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned())),
    );
    let pairs = url.query().unwrap_or_default().split('&');
    let query: Vec<(String, String)> = pairs
        .filter(|pair| !pair.is_empty())
        .map(|pair| pair.split_once('=').unwrap_or((pair, "")))
        .map(|(name, value)| (percent_decode(name), percent_decode(value)))
        .collect();
    let request = Signed {
        method: method.as_str(),
        path: &encode(url.path(), false),
        query: &query,
        headers: &signed,
        payload_hash: &payload_hash,
        amz_date: &date,
        region,
    };
    let authorization = authorization_for(service, credentials, &request);
    signed.push(("authorization".to_owned(), authorization));
    signed.retain(|(name, _)| name != "host");
    Ok(signed)
}
