//! Algorithms that learn from rows of numbers, as OpenSearch's ML Commons plugin trains them. A [`frame`] is a table of
//! rows, given in a [`request`] or made of documents; an [`algorithm`] learns a model from one, which then says something
//! about the rows of another.
//! <https://docs.opensearch.org/3.10/ml-commons-plugin/algorithms/>

pub mod algorithm;
pub mod anomalies;
pub mod calculate;
pub mod frame;
pub mod kmeans;
mod linear;
pub mod localize;
mod parameters;
mod random;
pub mod regression;
pub mod request;
mod shuffle;
pub mod summary;
#[cfg(test)]
mod testing;
pub mod times;

/// Why rows or parameters cannot be used: the status, type and reason of the answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fault {
    pub status: u16,
    pub kind: &'static str,
    pub reason: String,
    /// What is wrong, when OpenSearch's reason does not say it.
    pub cause: Option<&'static str>,
}

impl Fault {
    fn new(status: u16, kind: &'static str, reason: impl Into<String>) -> Self {
        Self {
            status,
            kind,
            reason: reason.into(),
            cause: None,
        }
    }

    /// Something in the request that cannot be used.
    #[must_use]
    pub fn argument(reason: impl Into<String>) -> Self {
        Self::new(400, "illegal_argument_exception", reason)
    }

    /// A parameter of the algorithm `name` that it cannot work with.
    fn parameter(name: &str, cause: &'static str) -> Self {
        Self {
            cause: Some(cause),
            ..Self::argument(format!("Unsupported algorithm: {name}"))
        }
    }

    /// A value that is `found` where a number has to be.
    fn no_number(found: &serde_json::Value) -> Self {
        let found = parameters::token(found);
        let reason =
            format!("Current token ({found}) not numeric, cannot use numeric value accessors");
        Self::new(400, "input_coercion_exception", reason)
    }

    /// A part of the request that is `found` where `expected` has to begin.
    fn token(expected: &str, found: &serde_json::Value) -> Self {
        let found = parameters::token(found);
        let reason = format!(
            "Failed to parse object: expecting token of type [{expected}] but found [{found}]"
        );
        Self::new(400, "parsing_exception", reason)
    }

    fn not_a_number() -> Self {
        Self::new(500, "runtime_exception", "the value isn't Double type")
    }
}
