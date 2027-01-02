//! `neural` (ADR 0341): the documents whose vectors are nearest to the one that a model makes of a text. The server asks
//! the model before it parses the search, and puts a `knn` query with the vector in its place ([`Neural::nearest`]), or why
//! there is none ([`refuse`]).
//! <https://docs.opensearch.org/3.10/query-dsl/specialized/neural/>

use serde_json::{Map, Value, json};

use super::{neural_sparse::parse::words, query::Query, query::object, shape_query::indexed};
use crate::{
    error::{ErrorKind, IndexError},
    json_tree::{Field, Kind, Node},
};

mod places;
pub mod semantic;

pub use places::each;

pub const NAME: &str = "neural";

/// How many documents a query finds that does not say.
const DEFAULT_K: u32 = 10;

/// What an error starts with that says all that is wrong with a query.
pub(super) const INVALID: &str = "Invalid neural query: ";

const TOKENS: &str = "query_tokens";
const ANALYZER: &str = "semantic_field_search_analyzer";

/// What a query may have besides its text and its model: these go to the `knn` query.
const PASSED_ON: [&str; 9] = [
    "k",
    "max_distance",
    "min_score",
    "filter",
    "boost",
    "_name",
    "expand_nested_docs",
    "method_parameters",
    "rescore",
];

/// What limits how many documents a query finds: only one at a time.
const LIMITS: [&str; 3] = ["k", "max_distance", "min_score"];

/// A parsed `neural` query.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Neural {
    pub field: String,
    pub text: Option<String>,
    pub image: Option<String>,
    pub model: Option<String>,
    limits: usize,
    has_analyzer: bool,
    has_tokens: bool,
}

impl Neural {
    /// Reads `{"v": {"query_text": "a cat", "model_id": "…", "k": 5}}`.
    ///
    /// # Errors
    ///
    /// OpenSearch's `parsing_exception` for what is no such query.
    pub fn read(body: &Node) -> Result<Self, IndexError> {
        let fields = object(NAME, body)?;
        let several = |first: &str, second: &str, pos| {
            let why = format!(
                "[{NAME}] query doesn't support multiple fields, found [{first}] and [{second}]"
            );
            Err(IndexError::parsing(why, pos))
        };
        let Some(field) = fields.first() else {
            return several(NAME, "null", body.end);
        };
        if let Some(second) = fields.get(1) {
            return several(&field.name, &second.name, second.pos);
        }
        let mut neural = Self {
            field: field.name.clone(),
            ..Self::default()
        };
        for param in object(NAME, &field.value)? {
            neural.take(param)?;
        }
        Ok(neural)
    }

    fn take(&mut self, param: &Field) -> Result<(), IndexError> {
        let name = param.name.as_str();
        let is_object = match param.value.kind {
            Kind::Null | Kind::Array(_) => {
                let token = param.value.token();
                let why = format!("[{NAME}] unknown token [{token}] after [{name}]");
                return Err(IndexError::parsing(why, param.value.pos));
            }
            Kind::Object(_) => true,
            _ => false,
        };
        let text = || Some(param.value.as_text());
        match (name, is_object) {
            ("query_text", false) => self.text = text(),
            ("query_image", false) => self.image = text(),
            ("model_id", false) => self.model = text(),
            (ANALYZER, false) => self.has_analyzer = true,
            (TOKENS, true) => {
                words(param.value.fields().unwrap_or_default())?;
                self.has_tokens = true;
            }
            ("filter" | "method_parameters" | "rescore", true)
            | ("boost" | "_name" | "expand_nested_docs", false) => {}
            (limit, false) if LIMITS.contains(&limit) => self.limits += 1,
            _ => {
                let why = format!("[{NAME}] query does not support [{name}]");
                return Err(IndexError::parsing(why, param.value.pos));
            }
        }
        Ok(())
    }

    /// Checks that a model can be asked.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` with all that is wrong.
    pub fn check(&self) -> Result<(), IndexError> {
        invalid(&self.wrong_for("KNN"))
    }

    /// Everything that is wrong with the query on a field of this `kind` with vectors. A `semantic` field has a model itself.
    fn wrong_for(&self, kind: &str) -> Vec<String> {
        let is_blank =
            |text: &Option<String>| text.as_ref().is_none_or(|text| text.trim().is_empty());
        let dense = |name: &str| {
            format!(
                "Target field is a {kind} field using a dense model. {name} is not supported since it is for the sparse model."
            )
        };
        let mut sparse = [
            (self.has_analyzer, dense(ANALYZER)),
            (self.has_tokens, dense(TOKENS)),
        ];
        let is_semantic = kind == "semantic";
        if is_semantic {
            sparse.reverse();
        }
        let wrong = [
            (
                is_blank(&self.text) && is_blank(&self.image),
                "Either query_text or query_image must be provided.".to_owned(),
            ),
            (
                self.limits > 1,
                "Only one of k, max_distance, or min_score can be provided".to_owned(),
            ),
            (
                self.model.is_none() && !is_semantic,
                "model_id must be provided.".to_owned(),
            ),
            (
                self.model.as_ref().is_some_and(String::is_empty),
                "model_id field can not be empty".to_owned(),
            ),
        ];
        let wrong = wrong.into_iter().chain(sparse);
        wrong
            .filter_map(|(is_wrong, why)| is_wrong.then_some(why))
            .collect()
    }

    /// Turns `query`, an object with this `neural` query, into a `knn` query for `vector`.
    pub fn nearest(&self, query: &mut Map<String, Value>, vector: Value) {
        let mut given = query.remove(NAME).unwrap_or_default();
        let given = given.get_mut(&self.field).and_then(Value::as_object_mut);
        let mut params = given.map(std::mem::take).unwrap_or_default();
        params.retain(|name, _| PASSED_ON.contains(&name.as_str()));
        if self.limits == 0 {
            params.insert("k".to_owned(), DEFAULT_K.into());
        }
        params.insert("vector".to_owned(), vector);
        query.insert("knn".to_owned(), json!({&self.field: params}));
    }
}

/// OpenSearch's error for a query with all that is `wrong`, if anything is.
fn invalid(wrong: &[String]) -> Result<(), IndexError> {
    if wrong.is_empty() {
        return Ok(());
    }
    let wrong = wrong.join("; ");
    Err(IndexError::illegal_argument(format!("{INVALID}{wrong}")))
}

/// Has the search that `query`, an object with a `neural` or `neural_sparse` query, is part of fail: an error of the type `kind`, or one with
/// `status` when Edgewit has no such type.
pub fn refuse(query: &mut Map<String, Value>, (kind, reason, status): (&str, &str, u16)) {
    let refused = json!({indexed::REFUSED: [kind, reason, status]});
    for query in query.values_mut() {
        *query = refused.clone();
    }
}

/// Whether [`refuse`] changed the query in `clause`.
#[must_use]
pub fn is_refused(clause: &Map<String, Value>) -> bool {
    clause
        .values()
        .any(|query| query.get(indexed::REFUSED).is_some())
}

/// The error of a model that was not asked, or that did not answer.
#[must_use]
pub fn refusal(kind: &str, reason: &str, status: u16) -> IndexError {
    let kind = match kind {
        "illegal_argument_exception" => ErrorKind::IllegalArgumentException,
        "illegal_state_exception" => ErrorKind::IllegalStateException,
        "security_exception" => ErrorKind::SecurityException,
        "resource_not_found_exception" => ErrorKind::ResourceNotFoundException,
        _ => ErrorKind::RemoteStatusException(status),
    };
    IndexError::of(kind, reason)
}

/// Parses a `neural` query that is still there: one that is wrong, that was refused, or that is not part of a search.
///
/// # Errors
///
/// Always, with the reason.
pub(super) fn parse(body: &Node) -> Result<Query, IndexError> {
    if let Some(refused) = refused(body) {
        return Err(refused);
    }
    if let Some(each) = semantic::read(body) {
        return each;
    }
    Neural::read(body)?.check()?;
    Err(indexed::unread(NAME))
}

/// Why the model of the query `body` gave nothing, when [`refuse`] put that there.
pub(super) fn refused(body: &Node) -> Option<IndexError> {
    let refused = body.fields()?.first()?;
    let refused = (refused.name == indexed::REFUSED).then(|| refused.value.to_value())?;
    let text = |at: usize| refused.get(at).and_then(Value::as_str).unwrap_or_default();
    let status = refused.get(2).and_then(Value::as_u64);
    let status = status.and_then(|status| status.try_into().ok());
    Some(refusal(text(0), text(1), status.unwrap_or(500)).of_read())
}

#[cfg(test)]
mod tests;
