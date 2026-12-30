//! `_plugins/_transform`: transforms, which write a document for each group of the documents of an index.
//! <https://docs.opensearch.org/3.10/im-plugin/index-transforms/transforms-apis/>

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
    ism::put_config,
};

mod refused;

const API: &str = "/_plugins/_transform";
const PREVIEW: &str = "/_plugins/_transform/_preview";

/// A fresh index with five sales, refreshed: two of the shop `a`, two of `b` and one without a shop.
async fn sales(prefix: &str) -> String {
    let name = unique_name(prefix);
    let body = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": {
            "at": {"type": "date"}, "shop": {"type": "keyword"}, "n": {"type": "integer"},
            "f": {"type": "double"}, "x": {"type": "text"}, "b": {"type": "boolean"},
        }},
    });
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    for (id, at, shop, n, f) in [
        ("1", "2026-01-01T00:10:00Z", json!("a"), 1, 1.5),
        ("2", "2026-01-01T00:20:00Z", json!("a"), 5, 2.5),
        ("3", "2026-01-01T01:10:00Z", json!("b"), 7, 3.5),
        ("4", "2026-01-02T01:10:00Z", json!("b"), 12, 4.25),
        ("5", "2026-01-02T01:30:00Z", json!(null), 3, 0.5),
    ] {
        let sale = json!({"at": at, "shop": shop, "n": n, "f": f, "x": "x", "b": n > 5});
        sell(&name, id, &sale).await;
    }
    name
}

async fn sell(index: &str, id: &str, sale: &Value) {
    let path = format!("/{index}/_doc/{id}?refresh=true");
    let (status, answer) = call("PUT", &path, Some(&sale.to_string())).await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
}

/// A transform of `source` with `changes`, where a `null` takes a field away.
fn transform(source: &str, changes: &Value) -> String {
    let mut transform = json!({
        "enabled": false,
        "schedule": {"interval": {"period": 1, "unit": "Minutes", "start_time": 1_602_100_553}},
        "description": "sales by shop",
        "source_index": source,
        "target_index": format!("{source}-target"),
        "data_selection_query": {"match_all": {}},
        "page_size": 2,
        "groups": [{"terms": {"source_field": "shop"}}],
        "aggregations": {"sum": {"sum": {"field": "n"}}},
    });
    for (name, value) in changes.as_object().expect("changes") {
        if value.is_null() {
            transform.as_object_mut().expect("fields").remove(name);
        } else {
            transform[name] = value.clone();
        }
    }
    json!({ "transform": transform }).to_string()
}

/// The largest `n` on each shard, and `reduce` for all of them.
fn scripted(reduce: &str) -> Value {
    json!({"scripted_metric": {
        "init_script": "state.most = params.least", "params": {"least": 0},
        "map_script": "state.most = Math.max(state.most, doc['n'].value)",
        "combine_script": "return state.most", "reduce_script": reduce,
    }})
}

#[rstest]
#[case::values(
    json!({"aggregations": {
        "sum": {"sum": {"field": "n"}}, "last": {"max": {"field": "at"}}, "least": {"min": {"field": "f"}},
        "mean": {"avg": {"field": "f"}}, "count": {"value_count": {"field": "n"}},
        "percent": {"percentiles": {"field": "f", "percents": [50]}},
    }}),
    json!([
        {
            "shop": null, "sum": 3.0, "last": 1_767_317_400_000_i64, "least": 0.5, "mean": 0.5,
            "count": 1.0, "percent": {"50.0": 0.5}, "_doc_count": 1, "transform._doc_count": 1,
        },
        {
            "shop": "a", "sum": 6.0, "last": 1_767_226_800_000_i64, "least": 1.5, "mean": 2.0,
            "count": 2.0, "percent": {"50.0": 2.5}, "_doc_count": 2, "transform._doc_count": 2,
        },
        {
            "shop": "b", "sum": 19.0, "last": 1_767_316_200_000_i64, "least": 3.5, "mean": 3.875,
            "count": 2.0, "percent": {"50.0": 4.25}, "_doc_count": 2, "transform._doc_count": 2,
        },
    ])
)]
#[case::days_and_numbers(
    json!({
        "groups": [
            {"date_histogram": {"source_field": "at", "target_field": "day", "fixed_interval": "1d"}},
            {"histogram": {"source_field": "n", "interval": 10}},
        ],
        "aggregations": null,
    }),
    json!([
        {"day": 1_767_225_600_000_i64, "n": 0.0, "_doc_count": 3, "transform._doc_count": 3},
        {"day": 1_767_312_000_000_i64, "n": 0.0, "_doc_count": 1, "transform._doc_count": 1},
        {"day": 1_767_312_000_000_i64, "n": 10.0, "_doc_count": 1, "transform._doc_count": 1},
    ])
)]
#[case::a_format_and_a_zone(
    json!({
        "groups": [{"date_histogram": {
            "source_field": "at", "calendar_interval": "1d", "format": "yyyy-MM-dd HH", "timezone": "Europe/Helsinki"
        }}],
        "aggregations": {"sum": {"sum": {"field": "n"}}},
    }),
    json!([
        {"at": "2026-01-01 00", "sum": 13.0, "_doc_count": 3, "transform._doc_count": 3},
        {"at": "2026-01-02 00", "sum": 15.0, "_doc_count": 2, "transform._doc_count": 2},
    ])
)]
#[case::a_query_and_booleans(
    json!({
        "data_selection_query": {"range": {"n": {"gte": 5}}},
        "groups": [{"terms": {"source_field": "b", "target_field": "large"}}],
    }),
    json!([
        {"large": false, "sum": 5.0, "_doc_count": 1, "transform._doc_count": 1},
        {"large": true, "sum": 19.0, "_doc_count": 2, "transform._doc_count": 2},
    ])
)]
#[case::an_aggregation_with_the_name_of_a_group(
    json!({"groups": [{"terms": {"source_field": "shop", "target_field": "key"}}], "aggregations": {
        "key": {"sum": {"field": "n"}}
    }}),
    json!([
        {"key": 3.0, "_doc_count": 1, "transform._doc_count": 1},
        {"key": 6.0, "_doc_count": 2, "transform._doc_count": 2},
        {"key": 19.0, "_doc_count": 2, "transform._doc_count": 2},
    ])
)]
#[case::scripts(
    json!({"data_selection_query": {"exists": {"field": "shop"}}, "aggregations": {
        "most": scripted("def most = 0; for (one in states) { most = Math.max(most, one) } return most"),
        "all": scripted("return ['text': 'x', 'list': [1, 2.5, true], 'time': ZonedDateTime.parse('2026-01-01T00:00:00Z')]"),
    }}),
    json!([
        {
            "shop": "a", "most": 5.0, "all": {"text": "x", "list": [1, 2.5, true], "time": "2026-01-01T00:00:00.000Z"},
            "_doc_count": 2, "transform._doc_count": 2,
        },
        {
            "shop": "b", "most": 12.0, "all": {"text": "x", "list": [1, 2.5, true], "time": "2026-01-01T00:00:00.000Z"},
            "_doc_count": 2, "transform._doc_count": 2,
        },
    ])
)]
#[tokio::test]
async fn a_preview_shows_the_documents(#[case] changes: Value, #[case] documents: Value) {
    let name = sales("transform-preview").await;
    let body = transform(&name, &changes);

    for path in [PREVIEW, API] {
        let answer = ok("POST", path, Some(&body)).await;
        assert_eq!(answer, json!({ "documents": documents }), "{path}");
    }

    delete_index_quietly(&name).await;
}

/// Writes the transform `id`, and answers its `_seq_no`.
async fn create(id: &str, body: &str) -> i64 {
    let (status, made) = put_config(&format!("{API}/{id}"), body).await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    made["_seq_no"].as_i64().expect("a number")
}

#[tokio::test]
async fn a_transform_is_written_changed_and_deleted() {
    let name = sales("transform-kept").await;
    let path = format!("{API}/{name}");
    let body = transform(&name, &json!({}));
    let seq_no = create(&name, &body).await;

    let mut shown = ok("GET", &path, None).await;
    assert!(shown["transform"]["updated_at"].take().is_i64(), "{shown}");
    assert!(
        shown["transform"]["schema_version"].take().is_i64(),
        "{shown}"
    );
    let expected = json!({
        "_id": name, "_version": 1, "_seq_no": seq_no, "_primary_term": 1,
        "transform": {
            "transform_id": name,
            "schema_version": null,
            "schedule": {"interval": {"start_time": 1_602_100_553, "period": 1, "unit": "Minutes"}},
            "metadata_id": null,
            "updated_at": null,
            "enabled": false,
            "enabled_at": null,
            "description": "sales by shop",
            "source_index": name,
            "data_selection_query": {"match_all": {"boost": 1.0}},
            "target_index": format!("{name}-target"),
            "page_size": 2,
            "groups": [{"terms": {"source_field": "shop", "target_field": "shop"}}],
            "aggregations": {"sum": {"sum": {"field": "n"}}},
            "continuous": false,
        },
    });
    assert_eq!(shown, expected);

    let conflict = |reason: String| {
        let reason = format!("[{name}]: version conflict, {reason}");
        (409, "version_conflict_engine_exception".to_owned(), reason)
    };
    let again = refused("PUT", &path, Some(&body)).await;
    let exists = "document already exists (current version [1])".to_owned();
    assert_eq!(again, conflict(exists));
    let late = refused(
        "PUT",
        &format!("{path}?if_seq_no=999999&if_primary_term=1"),
        Some(&body),
    )
    .await;
    let changed = format!(
        "required seqNo [999999], primary term [1]. current document has seqNo [{seq_no}] and primary term [1]"
    );
    assert_eq!(late, conflict(changed));

    let update = format!("{path}?if_seq_no={seq_no}&if_primary_term=1");
    let other = transform(&name, &json!({"target_index": "other"}));
    let status =
        |status: u16, reason: &str| (status, "status_exception".to_owned(), reason.to_owned());
    assert_eq!(
        refused("PUT", &update, Some(&other)).await,
        status(400, "Not allowed to modify [target_index]")
    );
    let longer = transform(&name, &json!({"page_size": 7}));
    let updated = ok("PUT", &update, Some(&longer)).await;
    assert_eq!(
        (&updated["_version"], &updated["transform"]["page_size"]),
        (&json!(2), &json!(7))
    );

    ok("POST", &format!("{path}/_start"), None).await;
    assert_eq!(ok("GET", &path, None).await["transform"]["enabled"], true);
    let enabled = format!(
        "[{name}] transform(s) are enabled, please disable them before deleting them or set force flag"
    );
    assert_eq!(refused("DELETE", &path, None).await, status(409, &enabled));
    ok("POST", &format!("{path}/_stop"), None).await;
    assert_eq!(ok("GET", &path, None).await["transform"]["enabled"], false);

    let deleted = ok("DELETE", &path, None).await;
    assert_eq!(deleted["errors"], false, "{deleted}");
    let item = &deleted["items"][0]["delete"];
    assert_eq!(
        (&item["_id"], &item["result"]),
        (&json!(name), &json!("deleted")),
        "{deleted}"
    );
    for (method, path) in [("GET", path.clone()), ("POST", format!("{path}/_start"))] {
        assert_eq!(
            refused(method, &path, None).await,
            status(404, "Transform not found")
        );
    }
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn transforms_are_listed_and_explained() {
    let name = sales("transform-list").await;
    let ids = ["a", "b", "c"].map(|end| format!("{name}-{end}"));
    for id in &ids {
        create(id, &transform(&name, &json!({}))).await;
    }

    let listed = |query: &str| ok_owned(format!("{API}?search={name}{query}"));
    let shown = |answer: &Value| -> Vec<Value> {
        let transforms = answer["transforms"].as_array().expect("transforms");
        transforms
            .iter()
            .map(|entry| entry["_id"].clone())
            .collect()
    };
    let all = listed("").await;
    assert_eq!(
        (&all["total_transforms"], shown(&all)),
        (&json!(3), ids.clone().map(Value::from).to_vec())
    );
    let page = listed("&size=1&from=1&sortDirection=desc").await;
    assert_eq!(
        (&page["total_transforms"], shown(&page)),
        (&json!(3), vec![json!(ids[1])])
    );

    let missing = format!("{name}-x");
    let explained = ok("GET", &format!("{API}/{},{missing}/_explain", ids[0]), None).await;
    let never_ran = json!({"metadata_id": null, "transform_metadata": null});
    assert_eq!(explained, json!({&ids[0]: never_ran, &missing: null}));

    ok("DELETE", &format!("{API}/{}", ids.join(",")), None).await;
    delete_index_quietly(&name).await;
}

async fn ok_owned(path: String) -> Value {
    ok("GET", &path, None).await
}

/// A schedule that is due in about three seconds, and then every minute.
fn soon() -> Value {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("after 1970");
    let start = u64::try_from(now.as_millis()).expect("a time") - 57_000;
    json!({"interval": {"period": 1, "unit": "Minutes", "start_time": start}})
}

/// The metadata of the transform `id` once it is as `wanted`.
async fn until(id: &str, wanted: impl Fn(&Value) -> bool) -> Value {
    for _ in 0..200 {
        let mut explained = ok("GET", &format!("{API}/{id}/_explain"), None).await;
        let found = explained[id]["transform_metadata"].take();
        if wanted(&found) {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    panic!("the transform {id} does not get there");
}

/// The documents of `target` in the order of their shops, as `transform._doc_count` and `sum`.
async fn totals(target: &str) -> Vec<(Value, Value, Value)> {
    ok("POST", &format!("/{target}/_refresh"), None).await;
    let path = format!("/{target}/_search?sort=shop&size=20");
    let found = ok("GET", &path, None).await;
    let hits = found["hits"]["hits"].as_array().expect("hits");
    let total = |hit: &Value| {
        let source = &hit["_source"];
        let of = |name: &str| source[name].clone();
        (of("shop"), of("transform._doc_count"), of("sum"))
    };
    hits.iter().map(total).collect()
}

#[tokio::test]
async fn a_run_writes_the_target_and_turns_the_transform_off() {
    let name = sales("transform-run").await;
    let target = format!("{name}-target");
    let body = transform(&name, &json!({"enabled": true, "schedule": soon()}));
    create(&name, &body).await;

    let done = until(&name, |found| found["status"] == "finished").await;

    let stats = &done["stats"];
    let counts = [
        "pages_processed",
        "documents_processed",
        "documents_indexed",
    ];
    assert_eq!(
        counts.map(|name| stats[name].clone()),
        [json!(3), json!(5), json!(3)],
        "{done}"
    );
    assert_eq!(
        totals(&target).await,
        [
            (json!("a"), json!(2), json!(6.0)),
            (json!("b"), json!(2), json!(19.0)),
            (json!(null), json!(1), json!(3.0)),
        ]
    );
    let mapping = ok("GET", &format!("/{target}/_mapping"), None).await;
    let properties = &mapping[&target]["mappings"]["properties"];
    assert_eq!(
        [
            &properties["shop"],
            &properties["sum"],
            &properties["transform"]
        ],
        [
            &json!({"type": "keyword"}),
            &json!({"type": "float"}),
            &json!({"properties": {"_doc_count": {"type": "long"}, "_id": {"type": "keyword"}}}),
        ],
        "{mapping}"
    );
    let shown = ok("GET", &format!("{API}/{name}"), None).await;
    assert_eq!(
        (&shown["_version"], &shown["transform"]["enabled"]),
        (&json!(3), &json!(false))
    );

    ok("DELETE", &format!("{API}/{name}"), None).await;
    delete_index_quietly(&target).await;
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn a_continuous_transform_follows_its_source() {
    let name = sales("transform-follow").await;
    let target = format!("{name}-target");
    let changes = json!({"enabled": true, "continuous": true, "schedule": soon()});
    create(&name, &transform(&name, &changes)).await;
    let covered = |indexed: u64| {
        let name = name.clone();
        move |found: &Value| {
            found["stats"]["documents_indexed"].as_u64() >= Some(indexed)
                && found["continuous_stats"]["documents_behind"][&name] == 0
        }
    };
    until(&name, covered(3)).await;

    sell(&name, "6", &json!({"shop": "b", "n": 1})).await;
    sell(&name, "7", &json!({"shop": "c", "n": 4})).await;
    let behind = until(&name, |found| {
        found["continuous_stats"]["documents_behind"][&name] == 2
    })
    .await;
    assert_eq!(behind["status"], "started", "{behind}");
    until(&name, covered(5)).await;

    assert_eq!(
        totals(&target).await,
        [
            (json!("a"), json!(2), json!(6.0)),
            (json!("b"), json!(3), json!(20.0)),
            (json!("c"), json!(1), json!(4.0)),
            (json!(null), json!(1), json!(3.0)),
        ]
    );
    ok("DELETE", &format!("{API}/{name}?force=true"), None).await;
    delete_index_quietly(&target).await;
    delete_index_quietly(&name).await;
}
