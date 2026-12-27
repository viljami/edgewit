//! Aggregations held against the answers of OpenSearch 3.10.1: `value_type` and results that JSON has no number for
//! (ADR 0292), `hdr` and aggregations on shapes (ADR 0356), `top_hits` on objects and samples (ADR 0357) and
//! `matrix_stats` (ADR 0391). The compat tests `value_types`, `hdr_percentiles`, `matrix_stats`, `shape_aggs` and
//! `best_objects` hold OpenSearch and Edgewit against the same lists.

use serde::Deserialize;

use super::*;
use crate::error::told::told;

#[derive(Deserialize)]
struct List {
    mappings: Value,
    documents: Vec<Value>,
    /// What the aggregations run on, by default everything.
    #[serde(default = "everything")]
    query: Value,
    /// Each aggregation with its result, or the text of its error.
    answers: Vec<(Value, Value)>,
}

fn everything() -> Value {
    json!({"match_all": {}})
}

fn index(list: &List) -> Indices {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Arc::new(Catalog::open(dir.path()).unwrap());
    let engine = Engine::new(catalog, dir.path(), MEMORY);
    engine.recover().unwrap();
    let mut meta = IndexMeta::new("items").unwrap();
    meta.mappings = Mappings::parse(&list.mappings).unwrap();
    engine.catalog().create(meta).unwrap();
    let (_, shard) = engine.index_for("items", "0").unwrap();
    for (id, document) in list.documents.iter().enumerate() {
        let source = document.to_string();
        shard
            .write(&id.to_string(), |_| Ok(Change::Index(source)))
            .unwrap();
    }
    engine.refresh("items").unwrap();
    Indices { _dir: dir, engine }
}

/// The result of `agg`, or its error as text.
fn answer(indices: &Indices, query: &Value, agg: &Value) -> Result<Value, IndexError> {
    let body = json!({"size": 0, "query": query, "aggs": {"a": agg}}).to_string();
    let node = json_tree::parse(&body).unwrap();
    let request = request::search(Some(&node), None, None)?;
    let result = search::search(&indices.engine.targets("items").unwrap(), &request)?;
    Ok(result.aggregations.unwrap()["a"].take())
}

/// The error of the shard, or of the request when that is refused first.
fn refusal(error: &IndexError) -> String {
    let told = told(error);
    let shard = told.strip_prefix("search_phase_execution_exception all shards failed <- ");
    shard.unwrap_or(&told).to_owned()
}

#[rstest]
#[case::value_type(include_str!("value_type.json"))]
#[case::hdr(include_str!("hdr.json"))]
#[case::matrix(include_str!("matrix.json"))]
#[case::best_objects(include_str!("best_objects.json"))]
#[case::found_objects(include_str!("found_objects.json"))]
#[case::shapes(include_str!("shapes.json"))]
#[case::sketches(include_str!("sketches.json"))]
fn answers_are_as_listed(#[case] list: &str) {
    let list: List = serde_json::from_str(list).unwrap();
    let indices = index(&list);
    let mut others = Vec::new();
    for (agg, expected) in &list.answers {
        let found =
            answer(&indices, &list.query, agg).unwrap_or_else(|error| refusal(&error).into());
        // Numbers read from text may differ in their last digit from those they were written from.
        let found: Value = serde_json::from_str(&found.to_string()).unwrap();
        if found != *expected {
            others.push(format!("{agg}\n  {expected}\n  {found}"));
        }
    }
    assert!(others.is_empty(), "{}", others.join("\n"));
}

/// OpenSearch answers a negative number with a 500, and so it does when the numbers are too far apart.
#[test]
fn a_histogram_takes_no_negative_number() {
    let list: List = serde_json::from_str(include_str!("hdr.json")).unwrap();
    let refused = answer(
        &index(&list),
        &list.query,
        &json!({"percentiles": {"field": "neg", "hdr": {}}}),
    );
    assert_eq!(
        refusal(&refused.unwrap_err()),
        "illegal_argument_exception [hdr] cannot record the negative value [-5.0], use [tdigest]"
    );
}

/// OpenSearch fails when objects are sorted by their score and something else.
#[test]
fn objects_are_sorted_by_their_score_too() {
    let list: List = serde_json::from_str(include_str!("found_objects.json")).unwrap();
    let best = json!({"top_hits": {"size": 4, "sort": [{"r.s": "desc"}, "_score"]}});
    let agg = json!({"nested": {"path": "r"}, "aggs": {"h": best}});
    let found = answer(&index(&list), &list.query, &agg).unwrap();
    let hits = found["h"]["hits"]["hits"].as_array().unwrap();
    let sorts: Vec<(i64, f64)> = hits
        .iter()
        .map(|hit| {
            let sort = &hit["sort"];
            (sort[0].as_i64().unwrap(), sort[1].as_f64().unwrap())
        })
        .collect();
    assert_eq!(sorts.len(), 4);
    let is_before = |a: &(i64, f64), b: &(i64, f64)| a.0 > b.0 || a.0 == b.0 && a.1 >= b.1;
    assert!(sorts.is_sorted_by(is_before), "{sorts:?}");
}

/// OpenSearch answers with a 500 and no reason.
#[rstest]
#[case::date(json!({"terms": {"field": "d", "value_type": "string"}}), "Field [d] of type [date]")]
#[case::boolean(json!({"rare_terms": {"field": "b", "value_type": "ip"}}), "Field [b] of type [boolean]")]
#[case::format(json!({"terms": {"field": "n", "value_type": "string", "format": "0"}}), "Field [n] of type [long]")]
fn some_values_have_no_text(#[case] agg: Value, #[case] field: &str) {
    let list: List = serde_json::from_str(include_str!("value_type.json")).unwrap();
    let refused = answer(&index(&list), &list.query, &agg).unwrap_err();
    assert_eq!(
        refusal(&refused),
        format!("illegal_argument_exception {field} has no text for a [value_type] of text")
    );
}
