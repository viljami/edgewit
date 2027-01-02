//! What a query asks of its model, and what it makes of the answer.

use edgewit_core::{
    json_tree,
    search::{
        neural::{self, Neural},
        neural_sparse::{self, NeuralSparse},
    },
};
use edgewit_neural_stats::usage::{self, Usage};
use serde_json::{Map, Value, json};

/// A query that needs a model.
#[derive(Debug, Clone)]
pub enum Asking {
    /// A `neural` query, for a vector.
    Vector(Neural),
    /// A `neural_sparse` query, for words with weights.
    Words(NeuralSparse),
}

impl Asking {
    /// Reads the query in `clause`; `None` for a wrong one.
    pub fn read(clause: &Map<String, Value>) -> Option<Self> {
        let body = |name: &str| {
            let body = clause.get(name)?;
            json_tree::parse(&body.to_string()).ok()
        };
        if let Some(body) = body(neural::NAME) {
            return Neural::read(&body).ok().map(Self::Vector);
        }
        let query = neural_sparse::given(&body(neural_sparse::NAME)?);
        query.ok().map(Self::Words)
    }

    /// What it is counted as.
    pub fn usage(&self) -> Usage {
        match self {
            Self::Vector(_) => usage::NEURAL,
            Self::Words(_) => usage::NEURAL_SPARSE,
        }
    }

    /// Whether it is for the numbers of tokens.
    pub const fn is_by_number(&self) -> bool {
        matches!(self, Self::Words(query) if query.is_by_number)
    }

    /// Its field, when a pipeline may say which model it is for.
    pub fn without_model(&self) -> Option<&str> {
        match self {
            Self::Vector(query) => query.model.is_none().then_some(&query.field),
            Self::Words(query) => query.model.is_none().then_some(&query.field),
        }
    }

    pub fn set_model(&mut self, model: Option<String>) {
        match self {
            Self::Vector(query) => query.model = model,
            Self::Words(query) => query.model = model,
        }
    }

    /// Whether it is right, now that no other model can come.
    pub fn check(&self) -> Result<(), edgewit_core::error::IndexError> {
        match self {
            Self::Vector(query) => query.check(),
            Self::Words(query) => neural_sparse::check(query),
        }
    }

    /// The model to ask; none for a query that finds its words on its own.
    pub fn model(&self) -> Option<&str> {
        match self {
            Self::Vector(query) => query.model.as_deref(),
            Self::Words(query) => query.asks(),
        }
    }

    /// The name of what is asked, and the body of the call.
    pub fn call(&self) -> (&'static str, Value) {
        match self {
            Self::Vector(query) => {
                // A text and its image are one input, in this order.
                let docs = [
                    query.text.clone().map(Value::from).or(Some(Value::Null)),
                    query.image.clone().map(Value::from),
                ];
                let docs: Vec<Value> = docs.into_iter().flatten().collect();
                let body = json!({"text_docs": docs, "return_number": true, "target_response": ["sentence_embedding"],
                    "parameters": {"content_type": "query"}});
                ("text_embedding", body)
            }
            Self::Words(query) => {
                let mut body = json!({"text_docs": [query.text]});
                if query.is_by_number {
                    body["parameters"] = json!({"sparse_embedding_format": "TOKEN_ID"});
                }
                ("sparse_encoding", body)
            }
        }
    }

    /// Takes what this query needs out of `answer`, that of `_predict`.
    ///
    /// # Errors
    ///
    /// The type of the error, its reason and its status, when it is not there.
    pub fn found(&self, answer: &mut Value) -> Result<Value, (String, String, u16)> {
        let first = answer.pointer_mut("/inference_results/0/output/0");
        let first = first.map(Value::take).unwrap_or_default();
        match self {
            Self::Vector(_) => {
                let vector = first
                    .get("data")
                    .filter(|vector| vector.is_array())
                    .cloned();
                vector.ok_or_else(|| {
                    let why = "the model's answer has no vector: its connector needs a post_process_function that finds it";
                    ("illegal_state_exception".to_owned(), why.to_owned(), 500)
                })
            }
            Self::Words(_) => {
                let words =
                    edgewit_ml::words::of(first.get("dataAsMap").and_then(Value::as_object));
                let words = words.map_err(|refused| {
                    ("illegal_argument_exception".to_owned(), refused.reason, 400)
                })?;
                Ok(words
                    .into_iter()
                    .next()
                    .map_or_else(|| json!({}), Value::Object))
            }
        }
    }

    /// Puts `found` into `clause`, where this query is.
    pub fn answered(&self, clause: &mut Map<String, Value>, found: Value) {
        match self {
            Self::Vector(query) => query.nearest(clause, found),
            Self::Words(query) => query.answered(clause, found),
        }
    }

    /// Whether a model says the same to both.
    pub fn is_same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Vector(one), Self::Vector(other)) => {
                (&one.model, &one.text, &one.image) == (&other.model, &other.text, &other.image)
            }
            (Self::Words(one), Self::Words(other)) => {
                (&one.model, &one.text, one.is_by_number)
                    == (&other.model, &other.text, other.is_by_number)
            }
            _ => false,
        }
    }
}
