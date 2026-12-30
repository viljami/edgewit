//! `hybrid` queries and what search pipelines make of their scores (ADR 0296), and `neural_sparse` queries (ADR 0344), against what OpenSearch 3.10.1 answered. The
//! compat tests ask OpenSearch the same lists again.

use std::collections::{BTreeMap, HashMap};

use super::{super::hybrid::give, *};
use crate::{
    search_pipeline::{Pipeline, State},
    settings::IndexSettings,
};

/// Documents, and searches of them on one shard or three, each with its answer or its error.
const HYBRID: &str = include_str!("hybrid.json");
const SPARSE: &str = include_str!("sparse.json");
/// With `explain`.
const EXPLAINED: &str = include_str!("explained.json");

fn index(list: &Value, shards: &Value) -> Items {
    let dir = tempfile::tempdir().unwrap();
    let engine = open(dir.path());
    let mut meta = IndexMeta::new("items").unwrap();
    let analysis = list.get("analysis").cloned().unwrap_or_else(|| json!({}));
    let settings = json!({"index": {"number_of_shards": shards, "analysis": analysis}});
    meta.settings = IndexSettings::parse(&settings).unwrap();
    meta.mappings = Mappings::parse(&list["mappings"]).unwrap();
    let analyzers = meta.settings.analyzers().unwrap();
    meta.mappings.bind(&analyzers).unwrap();
    engine.catalog().create(meta).unwrap();
    let items = Items { dir, engine };
    for (id, document) in list["documents"].as_array().unwrap().iter().enumerate() {
        items.put(&id.to_string(), document);
    }
    items.engine.refresh("items").unwrap();
    items
}

/// The search that `body` is, with what its pipeline makes of the scores.
fn parsed(body: &Value) -> Result<SearchRequest, IndexError> {
    let mut body = body.clone();
    let pipeline = body.as_object_mut().unwrap().remove("search_pipeline");
    let pipeline = pipeline.map(|pipeline| Pipeline::parse("p", &pipeline, None));
    let pipeline = pipeline.transpose()?;
    if let Some(pipeline) = &pipeline {
        pipeline.before(body.as_object_mut().unwrap(), &mut State::default(), 0)?;
    }
    let node = json_tree::parse(&body.to_string()).unwrap();
    let mut request = request::search(Some(&node), None, None)?;
    let fusion = pipeline.and_then(|pipeline| pipeline.fusion);
    give(&mut request, fusion.as_ref())?;
    Ok(request)
}

/// `explanation` as the list has it: the score, what it is called and what it is made of, as deep as `depth`. Where a
/// document lies in its shard differs between the two servers.
fn cut(explanation: &Value, depth: usize) -> Value {
    let name = explanation["description"].as_str().unwrap();
    let name = name.split(" in ").next().unwrap();
    let mut shown = vec![
        explanation["value"].clone(),
        name.split(" id ").next().into(),
    ];
    if depth > 1 {
        let details = explanation["details"].as_array().unwrap();
        shown.extend(details.iter().map(|detail| cut(detail, depth - 1)));
    }
    shown.into()
}

/// `result` as the list has it: hits that are equally good by their ids.
fn shown(result: &SearchResult, is_sorted: bool) -> Value {
    let hits = result.hits.iter().map(|hit| {
        let mut shown = vec![hit["_id"].clone(), hit["_score"].clone()];
        shown.extend(hit.get("sort").cloned());
        shown.extend(hit.get("_explanation").map(|explanation| {
            let mut told = cut(explanation, 3);
            if told[1].as_str().unwrap().contains("combination of") {
                let score = Some(&hit["_score"]).filter(|score| !score.is_null());
                assert_eq!(told[0].take(), *score.unwrap_or(&json!(0.0)));
            }
            told
        }));
        shown
    });
    let mut hits: Vec<Vec<Value>> = hits.collect();
    if !is_sorted {
        hits.sort_by_key(|hit| hit[0].as_str().unwrap().parse::<u32>().unwrap());
        hits.sort_by(|a, b| b[1].as_f64().unwrap().total_cmp(&a[1].as_f64().unwrap()));
    }
    let total = result.total.map(
        |(value, exact)| json!({"value": value, "relation": if exact { "eq" } else { "gte" }}),
    );
    let mut answer = json!({"total": total, "max_score": result.max_score, "hits": hits});
    if let Some(aggs) = &result.aggregations {
        let buckets = aggs["k"]["buckets"].as_array().unwrap().iter();
        let buckets = buckets.map(|bucket| json!([bucket["key"], bucket["doc_count"]]));
        answer["aggs"] = buckets.collect();
    }
    answer
}

/// What `items` answer to `body`, on this node alone or from the parts of several.
fn answered(items: &Items, body: &Value, parts: bool) -> Result<SearchResult, IndexError> {
    let request = parsed(body)?;
    let targets = items.targets();
    if !parts {
        return search(&targets, &request);
    }
    let (partials, _) = partial::shard_phase(&targets, &request)?;
    let metas = targets
        .iter()
        .map(|(meta, _)| (meta.name.clone(), meta.clone()));
    partial::reduce(partials, &metas.collect::<BTreeMap<_, _>>(), &request)
}

#[rstest]
fn the_answers_of_opensearch(
    #[values(HYBRID, SPARSE, EXPLAINED)] list: &str,
    #[values(false, true)] parts: bool,
) {
    let list: Value = serde_json::from_str(list).unwrap();
    let mut indices: HashMap<String, Items> = HashMap::new();
    let mut others = Vec::new();
    for case in list["answers"].as_array().unwrap() {
        let [shards, body, expected] = case.as_array().unwrap().as_slice() else {
            panic!("{case}");
        };
        let items = indices
            .entry(shards.to_string())
            .or_insert_with(|| index(&list, shards));
        let (found, expected) = match answered(items, body, parts) {
            Ok(result) => (shown(&result, body.get("sort").is_some()), expected.clone()),
            Err(error) => {
                // The compat tests hold the rest of the error against the list.
                let caused = |error: &IndexError| {
                    let detail = error.detail.clone()?;
                    detail.caused_by.or(detail.cause)
                };
                let deepest = std::iter::successors(Some(error), caused).last().unwrap();
                let expected = expected["error"].as_str().unwrap_or_default();
                // Places are those in a body that still has its pipeline.
                let place = deepest.reason.find(" at [");
                if expected.contains(&deepest.reason[..place.unwrap_or(deepest.reason.len())]) {
                    continue;
                }
                (deepest.reason.into(), expected.into())
            }
        };
        if found != expected {
            others.push(format!("{body}\n  {expected}\n  {found}"));
        }
    }
    assert!(others.is_empty(), "{}", others.join("\n"));
}
