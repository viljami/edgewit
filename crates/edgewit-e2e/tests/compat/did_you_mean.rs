//! What a request may have meant when it has a name wrong: the names near it that OpenSearch suggests.

use serde_json::{Value, json};

use crate::{
    call::call,
    index::{delete_index_quietly, put_index, unique_name},
};

/// Requests with a wrong name in them; `P` stands for the name of the test.
const REQUESTS: &[(&str, &str, &str)] = &[
    // Queries.
    ("POST", "/P-1/_search", r#"{"query":{"mtach":{}}}"#),
    ("POST", "/P-1/_search", r#"{"query":{"trem":{}}}"#),
    ("POST", "/P-1/_search", r#"{"query":{"match_phras":{}}}"#),
    ("POST", "/P-1/_search", r#"{"query":{"match_al":{}}}"#),
    ("POST", "/P-1/_search", r#"{"query":{"foo":{}}}"#),
    ("POST", "/P-1/_search", r#"{"query":{"macth_phrase":{}}}"#),
    ("POST", "/P-1/_search", r#"{"query":{"span_nea":{}}}"#),
    ("POST", "/P-1/_search", r#"{"query":{"nest":{}}}"#),
    ("POST", "/P-1/_search", r#"{"query":{"simple_query":{}}}"#),
    ("POST", "/P-1/_search", r#"{"query":{"MATCH":{}}}"#),
    (
        "POST",
        "/P-1/_search",
        r#"{"query":{"bool":{"filter":{"mtach":{"t":"a"}}}}}"#,
    ),
    (
        "POST",
        "/P-1/_search",
        r#"{"query":{"function_score":{"functions":[{"field_value_facto":{}}]}}}"#,
    ),
    // Fields of queries.
    ("POST", "/P-1/_search", r#"{"query":{"bool":{"shoud":[]}}}"#),
    (
        "POST",
        "/P-1/_search",
        r#"{"query":{"ids":{"value":["1"]}}}"#,
    ),
    (
        "POST",
        "/P-1/_search",
        r#"{"query":{"match_all":{"bost":1}}}"#,
    ),
    (
        "POST",
        "/P-1/_search",
        r#"{"query":{"script_score":{"scrip":{}}}}"#,
    ),
    (
        "POST",
        "/P-1/_search",
        r#"{"query":{"distance_feature":{"feild":"d"}}}"#,
    ),
    (
        "POST",
        "/P-1/_search",
        r#"{"query":{"rank_feature":{"feild":"d"}}}"#,
    ),
    (
        "POST",
        "/P-1/_search",
        r#"{"query":{"intervals":{"t":{"match":{"qery":"a"}}}}}"#,
    ),
    (
        "POST",
        "/P-1/_search",
        r#"{"query":{"combined_fields":{"feilds":["t"]}}}"#,
    ),
    (
        "POST",
        "/P-1/_search",
        r#"{"query":{"percolate":{"feild":"q"}}}"#,
    ),
    (
        "POST",
        "/P-1/_search",
        r#"{"query":{"terms":{"n":{"indx":"a","id":"1","path":"n"}}}}"#,
    ),
    // Aggregations.
    ("POST", "/P-1/_search", r#"{"aggs":{"a":{"trems":{}}}}"#),
    ("POST", "/P-1/_search", r#"{"aggs":{"a":{"sm":{}}}}"#),
    (
        "POST",
        "/P-1/_search",
        r#"{"aggs":{"a":{"data_histogram":{}}}}"#,
    ),
    ("POST", "/P-1/_search", r#"{"aggs":{"a":{"max_buckt":{}}}}"#),
    ("POST", "/P-1/_search", r#"{"aggs":{"a":{"foo":{}}}}"#),
    // Fields of aggregations.
    (
        "POST",
        "/P-1/_search",
        r#"{"aggs":{"a":{"terms":{"feild":"n"}}}}"#,
    ),
    (
        "POST",
        "/P-1/_search",
        r#"{"aggs":{"a":{"avg":{"feild":"n"}}}}"#,
    ),
    (
        "POST",
        "/P-1/_search",
        r#"{"aggs":{"a":{"histogram":{"field":"n","intervl":1}}}}"#,
    ),
    (
        "POST",
        "/P-1/_search",
        r#"{"aggs":{"a":{"date_histogram":{"field":"d","calendar_intervl":"day"}}}}"#,
    ),
    (
        "POST",
        "/P-1/_search",
        r#"{"aggs":{"a":{"range":{"field":"n","rangs":[]}}}}"#,
    ),
    (
        "POST",
        "/P-1/_search",
        r#"{"aggs":{"a":{"cardinality":{"field":"n","precision_treshold":1}}}}"#,
    ),
    (
        "POST",
        "/P-1/_search",
        r#"{"aggs":{"a":{"percentiles":{"field":"n","percent":[1]}}}}"#,
    ),
    (
        "POST",
        "/P-1/_search",
        r#"{"aggs":{"a":{"composite":{"source":[]}}}}"#,
    ),
    (
        "POST",
        "/P-1/_search",
        r#"{"aggs":{"a":{"geotile_grid":{"field":"p","precison":1}}}}"#,
    ),
    (
        "POST",
        "/P-1/_search",
        r#"{"aggs":{"a":{"moving_fn":{"buckets_pth":"a"}}}}"#,
    ),
    (
        "POST",
        "/P-1/_search",
        r#"{"aggs":{"a":{"composite":{"sources":[{"s":{"terms":{"feild":"n"}}}]}}}}"#,
    ),
    (
        "POST",
        "/P-1/_search",
        r#"{"aggs":{"a":{"composite":{"sources":[{"s":{"terms":{"field":"n","min_doc_cont":1}}}]}}}}"#,
    ),
    // Other parts of a search.
    ("POST", "/P-1/_search", r#"{"highlight":{"feilds":{}}}"#),
    (
        "POST",
        "/P-1/_search",
        r#"{"highlight":{"fields":{"t":{"fragment_siz":1}}}}"#,
    ),
    ("POST", "/P-1/_search", r#"{"collapse":{"feild":"n"}}"#),
    (
        "POST",
        "/P-1/_search",
        r#"{"rescore":{"query":{"rescor_query":{}}}}"#,
    ),
    ("POST", "/P-1/_search", r#"{"sort":[{"n":{"ordr":"asc"}}]}"#),
    ("POST", "/P-1/_search", r#"{"slice":{"idd":0,"max":2}}"#),
    (
        "POST",
        "/P-1/_search",
        r#"{"suggest":{"s":{"prefix":"a","completion":{"feild":"t"}}}}"#,
    ),
    // Parameters in the URL.
    ("GET", "/P-1/_search?pretyy", ""),
    ("GET", "/P-1/_search?szie=1", ""),
    ("GET", "/P-1/_search?sort_by=n", ""),
    ("GET", "/P-1/_search?ignore_unavailble=true", ""),
    ("GET", "/P-1/_search?foo=1", ""),
    ("GET", "/P-1/_search?szie=1&rout=2", ""),
    ("GET", "/_cluster/health?wait_for_statu=green", ""),
    ("PUT", "/P-1/_doc/1?refrsh=true", "{}"),
    ("GET", "/P-1?humn", ""),
    ("DELETE", "/P-1?timeot=1s", ""),
    // Settings of an index, aliases and templates.
    ("PUT", "/P-2", r#"{"settings":{"number_of_shard":1}}"#),
    (
        "PUT",
        "/P-2",
        r#"{"settings":{"index.refresh_intervl":"1s"}}"#,
    ),
    (
        "PUT",
        "/P-1/_settings",
        r#"{"index":{"number_of_replica":0}}"#,
    ),
    ("PUT", "/P-2", r#"{"settings":{"nothing_like_it":1}}"#),
    (
        "POST",
        "/_aliases",
        r#"{"actions":[{"add":{"index":"i","alias":"a"}},{"ad":{}}]}"#,
    ),
    ("POST", "/_aliases", r#"{"actions":[{"add":{"idx":"i"}}]}"#),
    ("POST", "/_aliases", r#"{"actions":{"remov":{}}}"#),
    ("POST", "/_aliases", r#"{"action":[]}"#),
    ("POST", "/_aliases", r#"{"actions":[{"add":[]}]}"#),
    ("PUT", "/_index_template/P-t", r#"{"index_pattern":["x"]}"#),
    ("PUT", "/_component_template/P-t", r#"{"templat":{}}"#),
    ("POST", "/_analyze", r#"{"txt":"a"}"#),
    ("POST", "/_reindex", r#"{"sourc":{}}"#),
    ("POST", "/_reindex", r#"{"src":{}}"#),
    ("POST", "/P-1/_update/1", r#"{"dco":{}}"#),
    ("POST", "/P-1/_rollover", r#"{"condition":{}}"#),
];

/// An error with those behind it, as `type: reason`.
fn shown(error: &Value) -> String {
    let text = |name: &str| error[name].as_str().unwrap_or_default();
    let own = format!("{}: {}", text("type"), text("reason"));
    match &error["caused_by"] {
        Value::Null => own,
        cause => format!("{own}\n    <- {}", shown(cause)),
    }
}

#[tokio::test]
async fn a_wrong_name_is_met_with_the_names_near_it() {
    let prefix = unique_name("did-you-mean");
    let index = format!("{prefix}-1");
    let mappings = json!({"mappings": {"properties": {
        "t": {"type": "text"}, "n": {"type": "integer"}, "d": {"type": "date"}, "p": {"type": "geo_point"},
    }}});
    let created = put_index(&index, Some(&mappings)).await;
    assert!(created.status().is_success());

    let mut lines = Vec::new();
    for (method, path, body) in REQUESTS {
        let own = |text: &str| text.replace("P-", &format!("{prefix}-"));
        let sent = (!body.is_empty()).then(|| own(body));
        let (status, answer) = call(method, &own(path), sent.as_deref()).await;
        let error = &answer["error"];
        let line = format!(
            "{method} {path} {body}\n  {status} {}\n  root {}",
            shown(error),
            shown(&error["root_cause"][0])
        );
        lines.push(line.replace(&prefix, "P"));
    }
    delete_index_quietly(&index).await;

    insta::assert_snapshot!(lines.join("\n"));
}
