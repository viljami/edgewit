//! Models as OpenSearch's ML Commons plugin has them (ADR 0340, 0342), without a network and without running them: what
//! connectors, models, their groups and their tasks are ([`connector`], [`model`], [`group`], [`task`]), how they are
//! kept ([`registry`]), what a model server is asked ([`predict`], [`template`], [`pre`]) and what its answer means
//! ([`post`], [`tensor`]), also bit by bit ([`stream`]). An algorithm can also learn a model from rows of numbers ([`edgewit_learn`]). A model can also run inside Edgewit ([`local`]), and is then asked for vectors ([`embedding`]),
//! for words ([`words`]), or how well texts answer a question ([`similarity`]). A model can be called so often ([`limit`]),
//! also by each user ([`controller`]). A node counts what it does with them ([`stats`]), and shows how they are doing
//! ([`profile`]).
//! <https://docs.opensearch.org/3.10/ml-commons-plugin/api/index/>

pub mod action;
pub mod agent;
pub mod answer;
pub mod client;
pub mod connector;
pub mod controller;
pub mod embedding;
pub mod fields;
pub mod group;
pub mod id;
pub mod jsonpath;
pub mod limit;
pub mod local;
pub mod model;
pub mod post;
pub mod pre;
pub mod predict;
pub mod profile;
pub mod registry;
pub mod served;
pub mod similarity;
pub mod stats;
pub mod stream;
pub mod task;
pub mod template;
pub mod tensor;
pub mod words;

/// Why a request is refused: the answer's status, and the type and reason of its error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub status: u16,
    pub kind: &'static str,
    pub reason: String,
    /// The type and reason of what caused it.
    pub cause: Option<(&'static str, String)>,
}

impl From<edgewit_learn::Fault> for Refusal {
    fn from(fault: edgewit_learn::Fault) -> Self {
        let cause = fault.cause.map(|cause| (fault.kind, cause.to_owned()));
        Self {
            cause,
            ..Self::new(fault.status, fault.kind, fault.reason)
        }
    }
}

impl Refusal {
    fn new(status: u16, kind: &'static str, reason: impl Into<String>) -> Self {
        Self {
            status,
            kind,
            reason: reason.into(),
            cause: None,
        }
    }

    /// A 400 for a body or a parameter that cannot be used.
    #[must_use]
    pub fn bad(reason: impl Into<String>) -> Self {
        Self::new(400, "illegal_argument_exception", reason)
    }

    /// A 400 for a request without what it has to hold.
    #[must_use]
    pub fn parse(reason: impl Into<String>) -> Self {
        Self::new(400, "parse_exception", reason)
    }

    /// What the plugin answers with a status of its own.
    #[must_use]
    pub fn status(status: u16, reason: impl Into<String>) -> Self {
        Self::new(status, "status_exception", reason)
    }
}
