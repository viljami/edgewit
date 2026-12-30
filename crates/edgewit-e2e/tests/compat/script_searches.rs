//! Painless scripts in searches: which documents match, their scores, their order and their fields, as OpenSearch 3.10.1
//! runs them. ADR 0488 has what Edgewit answers otherwise.
//! <https://docs.opensearch.org/3.10/query-dsl/specialized/script/>

use std::fmt::Write as _;

use serde_json::{Map, Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, unique_name},
    script_updates::line,
};

/// An index with a field of each type that scripts read, and four documents.
pub async fn index(prefix: &str) -> String {
    let index = unique_name(prefix);
    let mut properties: Map<String, Value> = [
        ("n", "long"),
        ("i", "integer"),
        ("d", "double"),
        ("f", "float"),
        ("hf", "half_float"),
        ("ul", "unsigned_long"),
        ("k", "keyword"),
        ("t", "text"),
        ("b", "boolean"),
        ("dt", "date"),
        ("dn", "date_nanos"),
        ("ip", "ip"),
        ("g", "geo_point"),
        ("v", "version"),
    ]
    .into_iter()
    .map(|(name, kind)| (name.to_owned(), json!({"type": kind})))
    .collect();
    let more = json!({
        "sf": {"type": "scaled_float", "scaling_factor": 100},
        "tf": {"type": "text", "fielddata": true},
        "bi": {"type": "binary", "doc_values": true},
        "nd": {"type": "long", "doc_values": false},
        "al": {"type": "alias", "path": "n"},
        "ne": {"type": "nested", "properties": {"x": {"type": "long"}}},
        "st": {"type": "keyword", "store": true},
    });
    properties.extend(more.as_object().unwrap().clone());
    let body = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": properties},
    });
    ok("PUT", &format!("/{index}"), Some(&body.to_string())).await;
    let docs = [
        json!({
            "n": 3, "i": 4, "d": 1.5, "f": 0.1, "hf": 0.1, "sf": 1.23, "ul": 18_446_744_073_709_551_615_u64,
            "k": "b", "t": "quick brown fox", "tf": "quick brown fox", "b": true,
            "dt": "2024-02-29T12:34:56.789Z", "dn": "2024-02-29T12:34:56.123456789Z", "ip": "10.0.0.1",
            "g": {"lat": 60.17, "lon": 24.94}, "bi": "aGVsbG8=", "nd": 7, "v": "1.2.3", "st": "kept",
            "ne": [{"x": 1}, {"x": 2}],
        }),
        json!({
            "n": [9, 1, 5], "d": [2.5, 0.5], "k": ["z", "a", "z"], "tf": "lazy dog", "t": "quick dog",
            "b": [true, false], "dt": ["2023-01-01", "2022-01-01"], "ip": ["::1", "1.2.3.4"],
        }),
        json!({"k": "c", "t": "other"}),
        json!({"n": -2, "t": "quick quick", "d": -1.0}),
    ];
    let mut bulk = String::new();
    for (id, doc) in (1..).zip(&docs) {
        writeln!(bulk, "{{\"index\":{{\"_id\":\"{id}\"}}}}\n{doc}").unwrap();
    }
    ok("POST", &format!("/{index}/_bulk?refresh=true"), Some(&bulk)).await;
    index
}

/// The hits of an answer without what every hit has, or the error.
pub fn brief(answer: &Value) -> Value {
    let Some(hits) = answer["hits"]["hits"].as_array() else {
        let mut answer = answer.clone();
        if let Some(Value::Array(shards)) = answer["error"].get_mut("failed_shards") {
            // Its name is another one on every server.
            for shard in shards {
                shard["node"] = json!("NODE");
            }
        }
        return answer;
    };
    let of = |hit: &Value| {
        let mut shown = json!([hit["_id"]]);
        for name in [
            "_score",
            "sort",
            "fields",
            "_source",
            "_explanation",
            "matched_queries",
        ] {
            if let Some(value) = hit.get(name).filter(|value| !value.is_null()) {
                shown.as_array_mut().unwrap().push(json!({name: value}));
            }
        }
        shown
    };
    let hits: Vec<Value> = hits.iter().map(of).collect();
    json!({"hits": hits, "max_score": answer["hits"]["max_score"], "total": answer["hits"]["total"]["value"]})
}

/// What each of `searches` answers on a new index.
pub async fn searched(prefix: &str, searches: Vec<(String, Value)>) -> String {
    let index = index(prefix).await;
    let path = format!("/{index}/_search");
    let mut answers = Vec::new();
    for (name, body) in searches {
        let (status, answer) = call("POST", &path, Some(&body.to_string())).await;
        let shown = line((status, brief(&answer))).replace(&index, "INDEX");
        answers.push(format!("{name}\n  {shown}"));
    }
    delete_index_quietly(&index).await;
    answers.join("\n")
}

/// The field `a` that `source` makes of the document `id`.
fn field(id: &str, source: &str) -> (String, Value) {
    let body = json!({
        "_source": false, "query": {"ids": {"values": [id]}},
        "script_fields": {"a": {"script": {"source": source, "params": {"p": 2}}}},
    });
    (format!("{id} {source}"), body)
}

fn named(body: Value) -> (String, Value) {
    let mut body = body;
    let name = body.to_string();
    if body.get("_source").is_none() {
        body["_source"] = json!(false);
    }
    (name, body)
}

/// The values of every type in one script, as the number of scripts that OpenSearch compiles is limited.
#[tokio::test]
async fn a_script_reads_the_values_of_a_document() {
    let mut all = vec![
        field(
            "1",
            "def m = [:]; for (f in ['n', 'i', 'd', 'f', 'hf', 'sf', 'ul', 'k', 'tf', 'b', 'dt', 'dn', 'ip', 'g', 'bi', 'al', '_id', 'st']) { m[f] = doc[f].value } m",
        ),
        field(
            "2",
            "def m = [:]; for (f in ['n', 'd', 'k', 'tf', 'b', 'dt', 'ip']) { m[f] = [doc[f], doc[f].value, doc[f].size()] } m",
        ),
        field(
            "3",
            "def m = [:]; for (f in ['n', 'd', 'tf', 'b', 'dt', 'ip', 'g', 'bi']) { m[f] = [doc[f].size(), doc[f].length, doc[f].empty] } m",
        ),
    ];
    let of_first = [
        "doc['t'].value",
        "doc['nd'].value",
        "doc['ne'].value",
        "doc['ne.x'].size()",
        "doc['zz'].value",
        "doc['_source'].value",
        "doc['_doc_count'].value",
        "doc['n'].values",
        "doc['n'].add(1)",
        "doc['n'].clear()",
        "doc['dt'][5]",
        "[doc['n'][-1], doc['n'].0, doc.n.value, doc.get('n').value, doc.containsKey('zz'), doc.containsKey('n')]",
        "doc.size()",
        "doc[1]",
        "[doc['g'].lat, doc['g'].lon, doc['g'].value.lat, doc['g'].arcDistance(60, 25), doc['g'].planeDistance(60, 25)]",
        "[doc['bi'].value.length, doc['bi'].value.utf8ToString(), doc['ip'].value.length(), '' + doc['g'].value]",
        "[doc['dt'].value.getYear(), doc['dt'].value.getMonth(), doc['dt'].value.toInstant().toEpochMilli(), doc['dt'].value.plusDays(1), doc['dn'].value.getNano()]",
        "doc['dt'].value.withZoneSameInstant(ZoneId.of('Europe/Helsinki')).toLocalTime().toString()",
        "doc['dt'].value.format(DateTimeFormatter.ofPattern('d.M.yyyy HH:mm'))",
        "ChronoUnit.DAYS.between(ZonedDateTime.parse('2024-01-01T00:00:00Z'), doc['dt'].value)",
        "[params.p + 1, params.size(), params._source.k, params['_source'].n, params.zz, params.doc['n'].value]",
        "params._source.ne.stream().mapToInt(o -> o.x).sum()",
        "params._fields['st'].value",
        "params._source.put('k', 'new'); params._source.k",
        "doc",
        "_score",
        "ctx",
        "[]",
        "[1, 'a', null, ['k': [true]]]",
        "['z': 1, 'a': [1.5f, 2L]]",
        "null",
        "1.0 / 0",
        "throw new RuntimeException('no')",
        "int x = 1 / 0; x",
        "zz",
    ];
    all.extend(of_first.iter().map(|source| field("1", source)));
    all.push(field("3", "doc['n'].value"));
    all.push(field("3", "doc['ip'].value"));
    let answers = searched("script-fields", all).await;

    insta::assert_snapshot!("script_fields", answers);
}

#[tokio::test]
async fn fields_are_made_by_scripts() {
    let on = |fields: Value| {
        named(json!({"query": {"ids": {"values": ["1"]}}, "script_fields": fields}))
    };
    let all = vec![
        on(json!({})),
        on(json!({"b": {"script": "2"}, "a": {"script": "1"}})),
        on(json!({"a": {"script": "1", "ignore_failure": true}})),
        on(json!({"a": {"script": "doc['zz'].value", "ignore_failure": true}})),
        on(json!({"a": {"script": "zz", "ignore_failure": true}})),
        on(json!({"a": {"script": "1", "zz": 1}})),
        on(json!({"a": "x"})),
        on(json!({"a": {"script": {"id": "no-such-script"}}})),
        on(json!({"a": {"script": {"source": "1", "lang": "zz"}}})),
        on(json!("a")),
        named(
            json!({"query": {"ids": {"values": ["3"]}}, "script_fields": {"a": {"script": "1"}}, "_source": true}),
        ),
        named(json!({
            "query": {"ids": {"values": ["1"]}}, "docvalue_fields": ["n"], "script_fields": {"n": {"script": "77"}}
        })),
        named(json!({
            "script_fields": (0..33).map(|n| (format!("f{n:02}"), json!({"script": "1"}))).collect::<Map<_, _>>()
        })),
    ];
    let answers = searched("script-made", all).await;

    insta::assert_snapshot!("script_made_fields", answers);
}

#[tokio::test]
async fn a_script_chooses_and_scores_documents() {
    let filter = |script: Value| named(json!({"query": {"script": script}}));
    let score = |body: Value| named(json!({"query": {"script_score": body}}));
    let quick = || json!({"match": {"t": "quick"}});
    let function = |body: Value| named(json!({"query": {"function_score": body}}));
    let mut all = vec![
        filter(json!({"script": "doc['n'].size() > 0"})),
        filter(
            json!({"script": {"source": "doc['n'].size() > params.a", "params": {"a": 1}}, "boost": 2.5, "_name": "q"}),
        ),
        filter(json!({"script": "doc['n'].value > 0"})),
        filter(json!({"script": "zz"})),
        filter(json!({"script": "1"})),
        filter(json!({"script": "_score > 1"})),
        filter(json!({"script": {"id": "no-such-script"}})),
        filter(json!({"script": {"source": "true", "lang": "zz"}})),
        filter(json!({"script": {"source": "true"}, "zz": 1})),
        filter(json!({})),
        named(json!({"query": {"bool": {
            "filter": [{"exists": {"field": "n"}}, {"script": {"script": "doc['n'].value > 0"}}]
        }}})),
        named(json!({"query": {"nested": {
            "path": "ne", "query": {"script": {"script": "doc['ne.x'].value == 2"}}
        }}})),
        named(json!({"query": {"terms_set": {"k": {
            "terms": ["a", "z", "b"], "minimum_should_match_script": {"source": "Math.min(params.num_terms, 2)"}
        }}}})),
        named(json!({"query": {"terms_set": {"k": {
            "terms": ["a", "b"], "minimum_should_match_script": {"source": "doc['n'].size()"}
        }}}})),
        score(json!({"query": quick(), "script": {"source": "_score * 2 + 1"}})),
        score(json!({"query": quick(), "script": {"source": "_score * 2 + 1"}, "boost": 3})),
        score(
            json!({"query": {"match_all": {}}, "script": {"source": "doc['n'].size()"}, "min_score": 1, "boost": 3}),
        ),
        score(
            json!({"query": {"match_all": {}}, "script": {"source": "params._source.t.length()"}}),
        ),
        score(json!({"query": {"match_all": {}}, "script": {"source": "1.0 / 0"}})),
        score(json!({"query": {"match_all": {}}, "script": {"source": "'a'"}})),
        score(json!({"query": {"match_all": {}}, "script": {"source": "zz"}})),
        score(json!({"query": {"match_all": {}}, "script": {"id": "no-such-script"}})),
        score(json!({"query": {"match_all": {}}})),
        score(json!({"script": {"source": "1"}})),
        function(
            json!({"query": quick(), "script_score": {"script": "doc['n'].size() + _score"}, "boost_mode": "replace"}),
        ),
        function(
            json!({"query": quick(), "script_score": {"script": "2"}, "boost_mode": "sum", "min_score": 2.5}),
        ),
        function(
            json!({"score_mode": "sum", "boost_mode": "replace", "functions": [
                {"script_score": {"script": "2"}, "weight": 3},
                {"filter": {"term": {"k": "b"}}, "script_score": {"script": {"source": "params.a", "params": {"a": 5}}}},
            ]}),
        ),
        function(json!({"script_score": {}})),
        function(json!({"script_score": {"script": "zz"}})),
    ];
    let functions = [
        "saturation(4, 2)",
        "sigmoid(2, 3, 2)",
        "decayNumericLinear(1, 2, 0, 0.5, doc['n'].size())",
        "decayNumericExp(1, 2, 0, 0.5, doc['n'].size())",
        "decayNumericGauss(1, 2, 0, 0.5, doc['n'].size())",
        "doc['g'].empty ? 0 : decayGeoLinear('60,25', '40km', '0km', 0.5, doc['g'].value)",
        "doc['g'].empty ? 0 : decayGeoGauss('60,25', '40km', '1km', 0.5, doc['g'].value)",
        "doc['dt'].empty ? 0 : decayDateLinear('2024-02-28', '10d', '0d', 0.5, doc['dt'].value)",
        "doc['dt'].empty ? 0 : decayDateExp('2024-02-28T00:00:00Z', '100d', '12h', 0.5, doc['dt'].value)",
        "doc['dt'].empty ? 0 : decayDateGauss('2024-02-28', '365d', '0d', 0.5, doc['dt'].value)",
        "termFreq('t', 'quick') + totalTermFreq('t', 'quick') + sumTotalTermFreq('t')",
    ];
    all.extend(functions.iter().map(|source| {
        named(json!({
            "query": {"script_score": {"query": {"match_all": {}}, "script": {"source": source}}}, "sort": ["_id"],
            "track_scores": true,
        }))
    }));
    let answers = searched("script-queries", all).await;

    insta::assert_snapshot!("script_queries", answers);
}

#[tokio::test]
async fn documents_are_sorted_by_scripts() {
    let sort = |kind: &str, script: &str, more: Value| {
        let mut entry = json!({"type": kind, "script": script});
        for (name, value) in more.as_object().unwrap() {
            entry[name] = value.clone();
        }
        named(json!({"sort": [{"_script": entry}, {"_id": "asc"}]}))
    };
    let raw = |entry: Value| named(json!({"sort": [entry]}));
    let key = "doc['k'].size() == 0 ? '~' : doc['k'].value";
    let all = vec![
        sort("number", "doc['n'].size()", json!({})),
        sort("number", "doc['n'].size()", json!({"order": "desc"})),
        sort("number", "doc['n'].size()", json!({"mode": "avg"})),
        sort("string", key, json!({})),
        sort("string", key, json!({"order": "desc"})),
        sort("number", "doc['n'].value", json!({})),
        sort("number", "params._source.t.length()", json!({})),
        sort("number", "'a'", json!({})),
        sort("string", "1", json!({})),
        sort("string", key, json!({"mode": "avg"})),
        sort("zz", "1", json!({})),
        sort("number", "1", json!({"mode": "zz"})),
        sort("number", "1", json!({"missing": "_last"})),
        sort("number", "1", json!({"zz": 1})),
        sort("number", "zz", json!({})),
        sort(
            "number",
            "doc['ne.x'].value",
            json!({"nested": {"path": "ne"}}),
        ),
        sort(
            "number",
            "doc['ne.x'].value",
            json!({"nested": {"path": "ne"}, "mode": "max"}),
        ),
        sort("number", "1", json!({"nested": {"path": "zz"}})),
        raw(json!({"_script": {"type": "number"}})),
        raw(json!({"_script": {"script": "1"}})),
        raw(json!({"_script": {"type": "number", "script": {"id": "no-such-script"}}})),
        raw(json!({"_script": {"type": "number", "script": {"source": "1", "lang": "zz"}}})),
        named(json!({
            "sort": [{"_script": {"type": "number", "script": "doc['n'].size()"}}, {"_id": "asc"}],
            "search_after": [1, "1"],
        })),
        named(json!({
            "query": {"match": {"t": "quick"}}, "track_scores": true,
            "sort": [{"_script": {"type": "number", "script": "_score * 10", "order": "desc"}}],
        })),
    ];
    let answers = searched("script-sorts", all).await;

    insta::assert_snapshot!("script_sorts", answers);
}

/// `_execute` with an index and a document that is in no index.
#[tokio::test]
async fn a_script_of_a_search_is_tried_out() {
    let index = index("script-tried").await;
    let document = json!({"n": [4, 2], "k": "q", "t": "quick a", "dt": "2024-01-02"});
    let on = |document: &Value| json!({"index": index, "document": document});
    let mut score = on(&document);
    score["query"] = json!({"match": {"t": "quick"}});
    let all = [
        ("filter", "doc['n'].value > 1", on(&document)),
        ("score", "doc['n'].value * 2", on(&document)),
        ("score", "_score > 0 ? 1 : 0", score),
        ("score", "_score", on(&document)),
        ("score", "doc['dt'].value.getYear()", on(&document)),
        ("filter", "doc['zz'].value == 1", on(&document)),
        ("filter", "doc.containsKey('new')", on(&json!({"new": "x"}))),
        ("filter", "1", on(&document)),
        ("filter", "true", on(&json!({"n": "x"}))),
        ("filter", "true", json!({"index": index})),
        ("filter", "true", json!({"document": {}})),
        (
            "filter",
            "true",
            json!({"index": "script-no-such-index", "document": {}}),
        ),
        ("field", "1", json!({"document": {}})),
        ("terms_set", "1", json!({"document": {}})),
    ];
    let mut answers = Vec::new();
    for (context, source, setup) in all {
        let body =
            json!({"script": {"source": source}, "context": context, "context_setup": setup});
        let path = "/_scripts/painless/_execute";
        let answer = call("POST", path, Some(&body.to_string())).await;
        let shown = line(answer).replace(&index, "INDEX");
        answers.push(format!("{context} {source} {setup}\n  {shown}").replace(&index, "INDEX"));
    }
    delete_index_quietly(&index).await;

    insta::assert_snapshot!("script_tried_out", answers.join("\n"));
}
