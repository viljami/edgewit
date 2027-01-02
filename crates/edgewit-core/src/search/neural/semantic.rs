//! `neural` on a `semantic` field (ADR 0510). What the query becomes depends on the index: on its model, and on whether its
//! texts are cut. Where indices differ, the search takes all that it becomes, and each index finds its own ([`by_index`]).

use serde_json::{Map, Value, json};

use super::{ANALYZER, NAME, Neural, TOKENS, invalid};
use crate::{
    catalog::IndexMeta,
    error::IndexError,
    java_hash,
    json_tree::Node,
    search::{
        metadata::Names,
        neural_sparse,
        query::{self, Query},
        refused::{Refused, Why},
    },
};

/// Where the queries of the indices are. Nobody else's is ever read: a field with this name is no `neural` query's.
const BY_INDEX: &str = "_edgewit_by_index";

/// What the parameters of [`NAME`] are for the query around the one on the embeddings.
const OUTER: [&str; 2] = ["boost", "_name"];

/// The parameters that only a dense model has, in the order in which OpenSearch's set gets them.
const DENSE_ONLY: [&str; 8] = [
    "query_image",
    "k",
    "max_distance",
    "min_score",
    "expand_nested_docs",
    "filter",
    "method_parameters",
    "rescore",
];

/// What searches a `semantic` field of an index.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Target {
    /// The field with the embeddings.
    embedding: String,
    /// The `nested` field with the parts of the texts, when they are cut.
    chunks: Option<String>,
    is_dense: bool,
    model: String,
    analyzer: Option<String>,
}

/// The indices that a query searches in the same way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Searched {
    pub indices: Vec<String>,
    target: Target,
}

/// The query on the embeddings of a field, which may still need its model.
#[derive(Debug, Clone, PartialEq)]
pub struct Placed {
    /// The object with the query.
    pub clause: Map<String, Value>,
    /// The path of the `nested` query around it, with its parameters.
    around: Option<(String, Map<String, Value>)>,
}

/// How a `neural` query on `field` searches the indices `metas`. None when no index has a `semantic` field there: the query
/// names its model itself.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for a field that is neither `semantic` nor a vector, and for indices whose fields do not
/// go together.
pub fn searched(field: &str, metas: &[IndexMeta]) -> Result<Vec<Searched>, IndexError> {
    let mut found: Vec<Searched> = Vec::new();
    let (mut dense, mut sparse, mut others) = (Vec::new(), Vec::new(), Vec::new());
    for meta in metas {
        let shown = format!("[{}/{}]", meta.name, meta.uuid);
        let Some(kind) = meta.mappings.named_type(field) else {
            continue;
        };
        let Some(semantic) = meta.mappings.semantic(field) else {
            if kind != "knn_vector" {
                return Err(IndexError::illegal_argument(format!(
                    "Failed to process the neural query against the field {field} because its type is not supported. It should \
                     be one of [semantic,knn_vector]"
                )));
            }
            others.push(shown);
            continue;
        };
        let info = semantic.info(field);
        let chunks = semantic.is_chunked().then(|| format!("{info}.chunks"));
        let embedding = format!("{}.embedding", chunks.as_ref().unwrap_or(&info));
        let is_dense = meta.mappings.named_type(&embedding) != Some("rank_features");
        if is_dense { &mut dense } else { &mut sparse }.push(shown);
        let target = Target {
            embedding,
            chunks,
            is_dense,
            model: semantic.search_model().to_owned(),
            analyzer: semantic.analyzer().map(str::to_owned),
        };
        let name = meta.name.as_str().to_owned();
        match found.iter_mut().find(|known| known.target == target) {
            Some(known) => known.indices.push(name),
            None => found.push(Searched {
                indices: vec![name],
                target,
            }),
        }
    }
    let wrong = if !found.is_empty() && !others.is_empty() {
        let semantic: Vec<String> = [dense, sparse].concat();
        format!(
            "The target field should be either a semantic field or a non-semantic field in all the target indices. It is a \
             semantic field in the indices: {} while not a semantic field in the indices {}.",
            semantic.join(", "),
            others.join(", ")
        )
    } else if !dense.is_empty() && !sparse.is_empty() {
        format!(
            "The target semantic field should be either use a dense model or a sparse model in all the target indices. It is a \
             dense model in the indices: {} while a sparse model in the indices: {}",
            dense.join(", "),
            sparse.join(", ")
        )
    } else {
        return Ok(found);
    };
    Err(IndexError::illegal_argument(format!(
        "Invalid neural query against the field {field}. Errors: {wrong}"
    )))
}

impl Searched {
    /// Whether a dense model embeds the texts.
    #[must_use]
    pub const fn is_dense(&self) -> bool {
        self.target.is_dense
    }

    /// What `query`, read from `clause`, becomes on these indices.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` with all that does not go with the field.
    pub fn place(&self, query: &Neural, clause: &Map<String, Value>) -> Result<Placed, IndexError> {
        let target = &self.target;
        let params = clause.get(NAME).and_then(|body| body.get(&query.field));
        let params = params.and_then(Value::as_object).cloned();
        let mut params = params.unwrap_or_default();
        let wrong = if target.is_dense {
            query.wrong_for("semantic")
        } else {
            wrong_for_sparse(&params)
        };
        invalid(&wrong)?;
        let model = query.model.clone().unwrap_or_else(|| target.model.clone());
        let outer: Map<String, Value> = OUTER
            .into_iter()
            .filter_map(|name| params.remove_entry(name))
            .collect();
        let (name, mut params) = if target.is_dense {
            params.insert("model_id".to_owned(), model.into());
            (NAME, params)
        } else {
            (neural_sparse::NAME, self.words(query, &params, &model))
        };
        let around = if let Some(chunks) = &target.chunks {
            Some((chunks.clone(), outer))
        } else {
            params.extend(outer);
            None
        };
        let body = Map::from_iter([(target.embedding.clone(), params.into())]);
        Ok(Placed {
            clause: Map::from_iter([(name.to_owned(), body.into())]),
            around,
        })
    }

    /// The parameters of the `neural_sparse` query for `given`, those of `query`, and its `model`.
    fn words(&self, query: &Neural, given: &Map<String, Value>, model: &str) -> Map<String, Value> {
        let text = || query.text.clone().unwrap_or_default();
        let own = given.get(ANALYZER).and_then(Value::as_str);
        let analyzer = own.or(self.target.analyzer.as_deref());
        let words = match (given.get(TOKENS), analyzer) {
            (Some(words), _) => json!({TOKENS: words}),
            (None, Some(analyzer)) if query.model.is_none() => {
                json!({"query_text": text(), "analyzer": analyzer})
            }
            _ => json!({"query_text": text(), "model_id": model}),
        };
        words.as_object().cloned().unwrap_or_default()
    }
}

impl Placed {
    /// The whole query, once the one on the embeddings has what its model says.
    #[must_use]
    pub fn whole(self) -> Map<String, Value> {
        let Some((path, mut params)) = self.around else {
            return self.clause;
        };
        params.extend([
            ("path".to_owned(), path.into()),
            ("query".to_owned(), self.clause.into()),
            ("score_mode".to_owned(), "max".into()),
        ]);
        Map::from_iter([("nested".to_owned(), params.into())])
    }
}

/// Everything in `params` that does not go with a sparse model.
fn wrong_for_sparse(params: &Map<String, Value>) -> Vec<String> {
    let text = |name: &str| params.get(name).map(crate::ingest::java::to_string);
    let empty = |name: &str| format!("{name} field can not be empty");
    let mut wrong = Vec::new();
    match (params.get(TOKENS), text("query_text").as_deref()) {
        (None, None) => wrong.push(format!("Either query_text or {TOKENS} must be provided")),
        (None, Some("")) => wrong.push(empty("query_text")),
        _ => {}
    }
    let ways = [TOKENS, "model_id", ANALYZER];
    if ways
        .iter()
        .filter(|name| params.contains_key(**name))
        .count()
        > 1
    {
        wrong.push(format!("{TOKENS}, model_id and {ANALYZER} can not coexist"));
    }
    let ways = ["model_id", ANALYZER].into_iter();
    wrong.extend(
        ways.filter(|name| text(name).as_deref() == Some(""))
            .map(empty),
    );
    let dense = DENSE_ONLY.into_iter();
    let mut dense: Vec<&str> = dense.filter(|name| params.contains_key(*name)).collect();
    java_hash::in_map_order(&mut dense, |name| name);
    if !dense.is_empty() {
        wrong.push(format!(
            "Target field is a semantic field using a sparse model. [{}] are not supported since they are for the dense model.",
            dense.join(", ")
        ));
    }
    wrong
}

/// Puts `queries` into `clause`, each with the indices that it is for. Other indices find nothing.
pub fn by_index(clause: &mut Map<String, Value>, queries: Vec<(Vec<String>, Map<String, Value>)>) {
    let mut each = Map::new();
    for (indices, query) in queries {
        each.extend(
            indices
                .into_iter()
                .map(|index| (index, query.clone().into())),
        );
    }
    *clause = Map::from_iter([(NAME.to_owned(), json!({BY_INDEX: each}))]);
}

/// Reads what [`by_index`] put into the query `body`; `None` for any other.
pub(super) fn read(body: &Node) -> Option<Result<Query, IndexError>> {
    let of_indices = body.fields()?.first()?;
    if of_indices.name != BY_INDEX {
        return None;
    }
    let each = of_indices.value.fields()?.iter();
    let each = each.map(|index| Ok((index.name.clone(), query::parse(&index.value)?)));
    let each = each.collect::<Result<Vec<_>, IndexError>>();
    Some(each.map(|each| Refused::because(Why::ByIndex(each))))
}

/// The query on the index with `names`, when `why` has one for each index.
pub(in crate::search) fn of_index(why: &Why, names: Option<Names<'_>>) -> Option<Query> {
    let Why::ByIndex(each) = why else {
        return None;
    };
    let mut each = each.iter();
    let own = names.and_then(|names| each.find(|(index, _)| index == names.index));
    Some(own.map_or(Query::MatchNone, |(_, query)| query.clone()))
}

#[cfg(test)]
mod tests;
