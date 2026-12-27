//! Where a search shows scores and `sort` values when `_score` is among its sort keys, against what OpenSearch 3.10.1
//! answered. The compat tests ask OpenSearch the same list again.

use super::*;

/// Documents, and searches of them on one shard or three with the text after their path, each with its answer.
const LIST: &str = include_str!("score_sorts.json");

/// The parts of an answer that the list has.
fn shown(answer: &Value) -> Value {
    const KEPT: [&str; 14] = [
        "hits",
        "max_score",
        "_id",
        "_score",
        "sort",
        "aggregations",
        "h",
        "k",
        "buckets",
        "key",
        "inner_hits",
        "n",
        "g",
        "a",
    ];
    match answer {
        Value::Object(fields) => fields
            .iter()
            .filter(|(name, _)| KEPT.contains(&name.as_str()))
            .map(|(name, value)| (name.clone(), shown(value)))
            .collect::<serde_json::Map<_, _>>()
            .into(),
        Value::Array(values) => values.iter().map(shown).collect(),
        value => value.clone(),
    }
}

fn index(list: &Value, shards: u64) -> Items {
    let dir = tempfile::tempdir().unwrap();
    let engine = open(dir.path());
    let mut meta = IndexMeta::new("items").unwrap();
    let settings = json!({"index": {"number_of_shards": shards}});
    meta.settings = crate::settings::IndexSettings::parse(&settings).unwrap();
    meta.mappings = Mappings::parse(&list["mappings"]).unwrap();
    engine.catalog().create(meta).unwrap();
    let items = Items { dir, engine };
    for (id, document) in list["documents"].as_array().unwrap().iter().enumerate() {
        items.put(&id.to_string(), document);
    }
    items.engine.refresh("items").unwrap();
    items
}

fn answered(items: &Items, body: &Value) -> Value {
    let node = json_tree::parse(&body.to_string()).unwrap();
    let request = request::search(Some(&node), None, None).unwrap();
    match search(&items.targets(), &request) {
        Ok(result) => {
            let mut answer = json!({"hits": {"max_score": result.max_score, "hits": shown(&result.hits.into())}});
            if let Some(aggs) = &result.aggregations {
                answer["aggregations"] = shown(&aggs.clone().into());
            }
            answer
        }
        Err(error) => {
            let reason = error
                .detail
                .as_ref()
                .and_then(|detail| detail.cause.as_ref());
            json!({"error": reason.map_or(&error.reason, |cause| &cause.reason)})
        }
    }
}

#[rstest]
#[case::one_shard(1)]
#[case::three_shards(3)]
fn the_answers_of_opensearch(#[case] shards: u64) {
    let list: Value = serde_json::from_str(LIST).unwrap();
    let items = index(&list, shards);
    let mut others = Vec::new();
    for case in list["answers"].as_array().unwrap() {
        // Only the server scrolls.
        if case[0] != shards || case[1] != "" {
            continue;
        }
        let found = answered(&items, &case[2]);
        if found != case[3] {
            others.push(format!("{}\n  {}\n  {found}", case[2], case[3]));
        }
    }
    assert!(others.is_empty(), "{}", others.join("\n"));
}
