//! The scripts that decide whether a monitor's trigger fires: what they see, what stops them, and how a monitor keeps them.

use serde_json::{Value, json};

use crate::{
    alerting::created,
    call::{call, ok},
    index::{delete_index_quietly, unique_name},
};

const MONITORS: &str = "/_plugins/_alerting/monitors";

/// An index with four documents.
async fn index(prefix: &str) -> String {
    let index = unique_name(prefix);
    let mappings = json!({"mappings": {"properties": {
        "host": {"type": "keyword"},
        "load": {"type": "long"},
        "free": {"type": "long"},
    }}});
    ok("PUT", &format!("/{index}"), Some(&mappings.to_string())).await;
    for (id, document) in [
        json!({"host": "a", "load": 1, "free": 3}),
        json!({"host": "a", "load": 5}),
        json!({"host": "b", "load": 2}),
        json!({"host": "c", "load": 9}),
    ]
    .iter()
    .enumerate()
    {
        let path = format!("/{index}/_doc/{id}?refresh=true");
        let (status, answer) = call("PUT", &path, Some(&document.to_string())).await;
        assert_eq!(status, 201, "{answer}");
    }
    index
}

fn monitor(index: &str, kind: &str, condition: &Value) -> Value {
    json!({
        "name": "conditions",
        "type": "monitor",
        "monitor_type": format!("{kind}_monitor"),
        "enabled": false,
        "schedule": {"period": {"interval": 1, "unit": "MINUTES"}},
        "inputs": [{"search": {"indices": [index], "query": {
            "size": 2,
            "query": {"match_all": {}},
            "sort": ["load"],
            "aggs": {
                "hosts": {
                    "terms": {"field": "host"},
                    "aggs": {
                        "load": {"sum": {"field": "load"}},
                        "all": {"stats": {"field": "load"}},
                        "free": {"avg": {"field": "free"}},
                    },
                },
                "pairs": {"composite": {"sources": [
                    {"h": {"terms": {"field": "host"}}},
                    {"l": {"terms": {"field": "load"}}},
                ]}},
            },
        }}}],
        "triggers": [{format!("{kind}_trigger"): {
            "id": "t1",
            "name": "many",
            "severity": "2",
            "condition": condition,
            "actions": [],
        }}],
    })
}

/// What the trigger says in a run that is only a trial.
async fn tried(monitor: &Value) -> Value {
    let path = format!("{MONITORS}/_execute?dryrun=true");
    ok("POST", &path, Some(&monitor.to_string())).await["trigger_results"]["t1"].take()
}

/// What stopped a script: the error that the plugin writes into its answer as a text, without the places in Java.
fn stopped(error: &Value) -> String {
    let Some(text) = error.as_str() else {
        return "no error".to_owned();
    };
    match serde_json::from_str::<Value>(text) {
        Ok(error) => {
            let stack = error["script_stack"].as_array().unwrap().iter();
            let of_script = |line: &&Value| !line.as_str().unwrap().starts_with("java.base/");
            let stack: Vec<&Value> = stack.filter(of_script).collect();
            let (reason, at, cause) = (&error["reason"], &error["position"], &error["caused_by"]);
            format!("{reason} {at}: {cause} {}", json!(stack))
        }
        Err(_) => text.to_owned(),
    }
}

async fn on_results(index: &str, script: Value) -> String {
    let monitor = monitor(index, "query_level", &json!({"script": script}));
    let trigger = tried(&monitor).await;
    format!(
        "{script}\n  {} {}",
        trigger["triggered"],
        stopped(&trigger["error"])
    )
}

#[tokio::test]
async fn a_condition_sees_the_run() {
    let index = index("alertconditions").await;
    let mut told = Vec::new();
    for script in [
        "return ctx.results[0].hits.total.value > 3",
        "ctx.results[0].hits.hits[0]._source.load == 2",
        "ctx.results.size() == 1 && ctx.results[0].hits.hits.length == 2",
        "ctx.results[0].aggregations.hosts.buckets[0].load.value > 5",
        "ctx.results[0].aggregations.hosts.buckets.stream().anyMatch(b -> b.load.value > 8)",
        "int n = 0; for (b in ctx.results[0].aggregations.hosts.buckets) { n += b.doc_count } n == 4",
        "boolean high(def b) { b.load.value > 8 } high(ctx.results[0].aggregations.hosts.buckets[2])",
        "ctx.results[0].put('a', 1) == null && ctx.results[0].a == 1",
        "ctx.monitor.name == 'conditions' && ctx.monitor.id == '' && ctx.monitor.version == 1",
        "ctx.monitor.enabled",
        "ctx.trigger.id == 't1' && ctx.trigger.getName() == 'many' && ctx.trigger.severity == '2'",
        "ctx.trigger.actions.isEmpty()",
        "ctx.alert == null && ctx.error == null",
        "ctx.periodEnd.toEpochMilli() - ctx.periodStart.toEpochMilli() == 60000",
        "ctx.periodStart.isBefore(ctx.periodEnd)",
        "ctx instanceof Map",
        "params.isEmpty() && params.zz == null",
    ] {
        told.push(on_results(&index, json!({"source": script, "lang": "painless"})).await);
    }
    told.push(
        on_results(
            &index,
            json!({
                "source": "ctx.results[0].hits.total.value > params.most",
                "lang": "painless",
                "params": {"most": 3.5},
            }),
        )
        .await,
    );
    delete_index_quietly(&index).await;
    insta::assert_snapshot!("a_condition_sees_the_run", told.join("\n"));
}

/// A condition that cannot tell fires, and says why.
#[tokio::test]
async fn what_stops_a_condition() {
    let index = index("alertconditions").await;
    let mut told = Vec::new();
    for script in [
        "ctx.foo == 1",
        "ctx.monitor.foo == 1",
        "ctx['results'] == null",
        "ctx.monitor.name = 'x'",
        "ctx.periodStart",
        "ctx.trigger.foo()",
        "1",
        "",
        "return null",
        "return tru",
        "def x = 'a'; x",
        "throw new IllegalArgumentException('no')",
        "ctx.trigger.actions[0].id == 'x'",
        "params.x = 3; true",
    ] {
        told.push(on_results(&index, json!({"source": script})).await);
    }
    delete_index_quietly(&index).await;
    insta::assert_snapshot!("what_stops_a_condition", told.join("\n"));
}

/// The buckets that `condition` picks: their positions.
async fn picked(index: &str, condition: Value) -> String {
    let mut monitor = monitor(index, "bucket_level", &condition);
    // OpenSearch finds nothing for a trigger whose id stands behind its condition.
    let trigger = &mut monitor["triggers"][0]["bucket_level_trigger"];
    trigger.as_object_mut().unwrap().remove("id");
    let path = format!("{MONITORS}/_execute?dryrun=true");
    let answer = ok("POST", &path, Some(&monitor.to_string())).await;
    assert_eq!(answer["input_results"]["error"], json!(null), "{condition}");
    let results = answer["trigger_results"].as_object().unwrap();
    let (id, trigger) = results.iter().next().unwrap();
    let result = &answer["input_results"]["results"][0]["aggregations"][id];
    let error = &trigger["error"];
    format!("{condition}\n  {} {error}", result["bucket_indices"])
}

#[tokio::test]
async fn a_condition_picks_buckets() {
    let index = index("alertconditions").await;
    let with = |paths: Value, script: Value, more: Value| {
        let mut condition = json!({
            "buckets_path": paths,
            "parent_bucket_path": "hosts",
            "script": script,
        });
        for (name, value) in more.as_object().unwrap() {
            condition[name] = value.clone();
        }
        condition
    };
    let on = |path: &str, script: &str, more: Value| {
        with(json!({"v": path}), json!({"source": script}), more)
    };
    let of_pairs = |filter: Value| {
        let more = json!({"parent_bucket_path": "pairs", "composite_agg_filter": filter});
        on("_count", "true", more)
    };
    let none = || json!({});
    let mut told = Vec::new();
    for condition in [
        on("_count", "params.v > 1", none()),
        on("load", "params.v > 5", none()),
        on("all.max", "params.v > 4", none()),
        on("free", "params.v == null", none()),
        on("free", "Double.isNaN(params.v)", none()),
        on(
            "free",
            "params.v == 0",
            json!({"gap_policy": "insert_zeros"}),
        ),
        on("zz", "params.v == null", none()),
        with(
            json!({"v": "_count"}),
            json!({"source": "params.v > params.most", "params": {"most": 1, "v": 0}}),
            none(),
        ),
        with(json!("_count"), json!("params._value > 1"), none()),
        with(
            json!(["_count", "load"]),
            json!("params._value0 == 1 && params._value1 > 5"),
            none(),
        ),
        with(json!({}), json!("true"), none()),
        on(
            "_count",
            "def all = [1, 2]; return all.stream().anyMatch(x -> x == params.v)",
            none(),
        ),
        on("_count", "params.v = 5; return true", none()),
        on("_count", "true", json!({"filter": {"include": ["a"]}})),
        on("_count", "true", json!({"filter": {"exclude": ["a"]}})),
        on(
            "_count",
            "true",
            json!({"filter": {"include": "[ab]", "exclude": "b"}}),
        ),
        on(
            "_count",
            "true",
            json!({"filter": {"include": {"partition": 0, "num_partitions": 2}}}),
        ),
        of_pairs(json!({"h": {"include": ["a"]}})),
        of_pairs(json!({"h": {"include": ["a"]}, "l": {"include": [1]}})),
        of_pairs(json!({"h": {"include": ["a"]}, "l": {"exclude": [1]}})),
        of_pairs(json!({"h": {"include": "a|b"}, "l": {"exclude": "1"}})),
        of_pairs(json!({})),
    ] {
        told.push(picked(&index, condition).await);
    }
    delete_index_quietly(&index).await;
    insta::assert_snapshot!("a_condition_picks_buckets", told.join("\n"));
}

/// A monitor shows its condition with what it did not say, and keeps one that cannot run.
#[tokio::test]
async fn how_a_monitor_keeps_its_condition() {
    let index = index("alertconditions").await;
    let of_results = |script: Value| ("query_level", json!({"script": script}));
    let of_buckets = |more: Value| {
        let mut condition = json!({
            "buckets_path": {"v": "_count"},
            "parent_bucket_path": "hosts",
            "script": "params.v > 1",
        });
        for (name, value) in more.as_object().unwrap() {
            condition[name] = value.clone();
        }
        ("bucket_level", condition)
    };
    let mut told = Vec::new();
    for (kind, condition) in [
        of_results(json!({"source": "1 > 0"})),
        of_results(json!({"source": "1 > 0", "params": {}, "options": {}})),
        of_results(json!({"source": "1 > 0", "params": {"b": [1, {"c": null}], "a": 1.50}})),
        of_results(json!({"source": {"a": 1}})),
        of_results(json!({"source": "foo bar("})),
        of_buckets(json!({})),
        of_buckets(json!({"buckets_path": "_count"})),
        of_buckets(json!({"buckets_path": ["_count", "load"], "gap_policy": "insert_zeros"})),
        of_buckets(json!({"script": {"id": "nope", "params": {"a": 1}}})),
        of_buckets(json!({"script": {"source": "v", "lang": "expression"}})),
        of_buckets(json!({"filter": {"include": [1]}})),
        of_buckets(json!({"filter": {"include": "[ab]", "exclude": "b"}})),
        of_buckets(json!({"filter": {"include": {"partition": 0, "num_partitions": 2}}})),
        of_buckets(json!({"composite_agg_filter": {"h": {"include": ["a"]}}})),
    ] {
        let monitor = created("POST", MONITORS, &monitor(&index, kind, &condition)).await;
        let path = format!("{MONITORS}/{}", monitor["_id"].as_str().unwrap());
        let kept = ok("GET", &path, None).await;
        ok("DELETE", &path, None).await;
        let trigger = &kept["monitor"]["triggers"][0][format!("{kind}_trigger")];
        told.push(format!("{condition}\n  {}", trigger["condition"]));
    }
    delete_index_quietly(&index).await;
    insta::assert_snapshot!("how_a_monitor_keeps_its_condition", told.join("\n"));
}

#[tokio::test]
async fn a_condition_that_cannot_be_read_is_refused() {
    let index = index("alertconditions").await;
    let mut told = Vec::new();
    for script in [
        json!({"id": "nope"}),
        json!({"source": "1 > 0", "lang": "expression"}),
        json!({"id": "nope", "lang": "painless"}),
        json!({"lang": "painless"}),
        json!({"source": "1 > 0", "options": {"a": "b"}}),
    ] {
        let monitor = monitor(&index, "query_level", &json!({"script": script}));
        let (status, answer) = call("POST", MONITORS, Some(&monitor.to_string())).await;
        told.push(format!("{script}\n  {status} {}", answer["error"]));
    }
    delete_index_quietly(&index).await;
    insta::assert_snapshot!(
        "a_condition_that_cannot_be_read_is_refused",
        told.join("\n")
    );
}
