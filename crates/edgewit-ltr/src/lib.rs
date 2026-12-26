//! Learning to rank as OpenSearch's plugin has it (ADR 0347): features ([`feature`]) and sets of them ([`set`]), models
//! ([`model`]) and how they turn the scores of the features into one ([`ranker`]), and the expressions that derive a feature
//! from others ([`expression`]). [`asked`] has the requests about sets. It does not search or keep anything.
//! <https://docs.opensearch.org/3.10/search-plugins/ltr/index/>

pub mod asked;
pub mod element;
pub mod expression;
pub mod feature;
mod fields;
pub mod model;
pub mod normalizer;
pub mod ranker;
pub mod set;

/// Why something is refused: the type and reason of the error, and those of what caused it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub kind: &'static str,
    pub reason: String,
    pub cause: Option<Box<Refusal>>,
}

impl Refusal {
    fn new(kind: &'static str, reason: impl Into<String>) -> Self {
        Self {
            kind,
            reason: reason.into(),
            cause: None,
        }
    }

    /// A value that cannot be used.
    #[must_use]
    pub fn bad(reason: impl Into<String>) -> Self {
        Self::new("illegal_argument_exception", reason)
    }

    /// Something that does not have the fields it should.
    #[must_use]
    pub fn parsing(reason: impl Into<String>) -> Self {
        Self::new("parsing_exception", reason)
    }

    /// Adds what the JSON parser said.
    fn because(self, err: &serde_json::Error) -> Self {
        Self {
            cause: Some(Box::new(Self::new("json_parse_exception", err.to_string()))),
            ..self
        }
    }

    /// This as an error of the field `name` of the object `parser`, whose value could not be read.
    fn in_field(self, parser: &str, name: &str) -> Self {
        let inner = if self.kind == "parsing_exception" {
            self
        } else {
            let reason = self.reason.clone();
            self.within("parsing_exception", reason)
        };
        let reason = format!("[{parser}] failed to parse field [{name}]");
        inner.within(fields::WRONG, reason)
    }

    /// Puts this in an error with `kind` and `reason`.
    #[must_use]
    pub fn within(self, kind: &'static str, reason: impl Into<String>) -> Self {
        Self {
            cause: Some(Box::new(self)),
            ..Self::new(kind, reason)
        }
    }
}
