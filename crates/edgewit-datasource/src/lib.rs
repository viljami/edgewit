//! Data outside Edgewit (ADR 0513), as the data sources of OpenSearch's SQL plugin: what a source is ([`source`]), how a
//! query of PPL is written in the language of Prometheus ([`promql`]), what a request asks a server
//! ([`direct`], [`resource`]) and what its answers say ([`answer`]). Nothing here calls a server.

pub mod answer;
pub mod direct;
pub mod promql;
pub mod resource;
pub mod source;

/// Why a request is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fault {
    pub status: u16,
    /// The name of OpenSearch's exception: `IllegalArgumentException`.
    pub kind: &'static str,
    pub details: String,
    /// Whether the body of the request is at fault. OpenSearch answers that as all its APIs do, and the rest in the shape
    /// of the plugin.
    pub is_of_body: bool,
}

impl Fault {
    fn new(status: u16, kind: &'static str, details: impl Into<String>) -> Self {
        Self {
            status,
            kind,
            details: details.into(),
            is_of_body: false,
        }
    }

    /// Something that cannot be used.
    #[must_use]
    pub fn bad(details: impl Into<String>) -> Self {
        Self::new(400, "IllegalArgumentException", details)
    }

    /// A body that does not read as what it has to be.
    #[must_use]
    pub fn of_body(details: impl Into<String>) -> Self {
        Self {
            is_of_body: true,
            ..Self::bad(details)
        }
    }

    /// There is no such source.
    #[must_use]
    pub fn missing(details: impl Into<String>) -> Self {
        Self::new(404, "DataSourceNotFoundException", details)
    }

    /// What the server behind a source did wrong.
    #[must_use]
    pub fn of_server(details: impl Into<String>) -> Self {
        Self::new(500, "PrometheusClientException", details)
    }
}

/// `text` as a part of a URL.
#[must_use]
pub fn encoded(text: &str) -> String {
    let mut encoded = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            let digits = b"0123456789ABCDEF";
            encoded.push('%');
            encoded.push(char::from(digits[usize::from(byte >> 4)]));
            encoded.push(char::from(digits[usize::from(byte & 15)]));
        }
    }
    encoded
}

/// `path` with `pairs` after it.
#[must_use]
pub fn with_query<N: AsRef<str>, V: AsRef<str>>(path: &str, pairs: &[(N, V)]) -> String {
    let pairs = pairs
        .iter()
        .map(|(name, value)| [encoded(name.as_ref()), encoded(value.as_ref())].join("="));
    let query = pairs.collect::<Vec<_>>().join("&");
    if query.is_empty() {
        path.to_owned()
    } else {
        [path, &query].join("?")
    }
}

#[cfg(test)]
mod tests;
