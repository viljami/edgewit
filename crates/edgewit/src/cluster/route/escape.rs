//! Percent-decoding of the parts of a request path.

/// `text` with `%XX` escapes decoded; invalid escapes stay as they are.
#[must_use]
pub fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let escaped = (bytes[at] == b'%')
            .then(|| bytes.get(at + 1..at + 3))
            .flatten()
            .and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok());
        if let Some(byte) = escaped {
            out.push(byte);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The last custom `routing` in the query of `uri`, decoded; an empty one is none, as in OpenSearch (ADR 0097).
#[must_use]
pub fn routing(uri: &axum::http::Uri) -> Option<String> {
    let axum::extract::Query(query) =
        axum::extract::Query::<Vec<(String, String)>>::try_from_uri(uri).ok()?;
    query
        .into_iter()
        .rev()
        .find(|(name, _)| name == "routing")
        .map(|(_, value)| value)
        .filter(|routing| !routing.is_empty())
}
