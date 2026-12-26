use rstest::rstest;

use super::*;

const NOW: i64 = 1_798_048_667_372;

fn trigger(id: &str) -> Value {
    json!({"query_level_trigger": {
        "id": id,
        "name": "many",
        "severity": "1",
        "condition": {"script": {"source": "ctx.results[0].hits.total.value > 1", "lang": "painless"}},
        "actions": [],
    }})
}

/// One with the message `says`.
fn documents_trigger(says: &str) -> Value {
    json!({"document_level_trigger": {
        "id": "d1",
        "name": "west",
        "severity": "1",
        "condition": {"script": {"source": "query[name=west]", "lang": "painless"}},
        "actions": [{
            "id": "a1",
            "name": "tell",
            "destination_id": "c1",
            "message_template": {"source": says, "lang": "mustache"},
            "throttle_enabled": false,
        }],
    }})
}

/// Documents are only read for messages that show them.
#[rstest]
#[case::no_message(json!({"triggers": []}), false)]
#[case::one_without_documents(json!({"triggers": [trigger("t1")]}), false)]
#[case::one_with_documents(json!({
    "monitor_type": "doc_level_monitor",
    "inputs": [{"doc_level_input": {"indices": ["logs"]}}],
    "triggers": [documents_trigger("{{#ctx.alerts}}{{#sample_documents}}x{{/sample_documents}}{{/ctx.alerts}}")],
}), true)]
#[case::one_with_their_ids(json!({
    "monitor_type": "doc_level_monitor",
    "inputs": [{"doc_level_input": {"indices": ["logs"]}}],
    "triggers": [documents_trigger("{{#ctx.alerts}}{{related_doc_ids}}{{/ctx.alerts}}")],
}), false)]
fn a_monitor_knows_whether_it_shows_documents(#[case] more: Value, #[case] expected: bool) {
    assert_eq!(parse(&monitor(&more)).unwrap().shows_documents(), expected);
}

fn monitor(more: &Value) -> Value {
    let mut monitor = json!({
        "type": "monitor",
        "name": "errors",
        "monitor_type": "query_level_monitor",
        "enabled": true,
        "schedule": {"period": {"interval": 1, "unit": "MINUTES"}},
        "inputs": [{"search": {"indices": ["logs"], "query": {"size": 1}}}],
        "triggers": [trigger("t1")],
    });
    for (name, value) in more.as_object().unwrap() {
        monitor[name] = value.clone();
    }
    monitor
}

fn parse(value: &Value) -> Result<Monitor, Refusal> {
    Monitor::parse(value, NOW, &mut || "made".to_owned())
}

#[rstest]
#[case::a_search(json!({}))]
#[case::over_documents(json!({
    "monitor_type": "doc_level_monitor",
    "inputs": [{"doc_level_input": {"description": "d", "indices": ["logs"], "queries": [], "fan_out_enabled": true}}],
    "triggers": [documents_trigger("a")],
}))]
#[case::for_dashboards(json!({"ui_metadata": {"search": {"searchType": "query"}}}))]
#[case::over_buckets(json!({"monitor_type": "bucket_level_monitor", "triggers": []}))]
#[case::an_api(json!({"monitor_type": "cluster_metrics_monitor", "inputs": [{"uri": {
    "api_type": "CLUSTER_HEALTH",
    "path": "_cluster/health",
    "path_params": "",
    "url": "http://localhost:9200/_cluster/health",
    "clusters": [],
}}]}))]
#[case::nothing_to_look_at(json!({"inputs": [], "triggers": []}))]
fn a_monitor_is_shown_as_it_was_given(#[case] more: Value) {
    let mut expected = monitor(&more);
    let shown = parse(&expected).unwrap().render();
    expected["schema_version"] = json!(9);
    expected["enabled_time"] = json!(NOW);
    expected["last_update_time"] = json!(NOW);
    expected["owner"] = json!("alerting");
    assert_eq!(shown, expected);
}

#[rstest]
#[case::on(json!({}))]
#[case::off(json!({"enabled": false}))]
fn a_monitor_that_was_kept_is_the_same(#[case] more: Value) {
    let mut kept = parse(&monitor(&more)).unwrap();
    kept.updated = NOW + 5;
    assert_eq!(Monitor::read(&kept.render()), Ok(kept));
}

#[test]
fn a_monitor_is_on_and_looks_at_results_unless_it_says_otherwise() {
    let shown = parse(&monitor(&json!({"enabled": null, "monitor_type": null})));
    let shown = shown.unwrap();
    assert_eq!((shown.enabled, shown.kind), (Some(NOW), Kind::Query));
}

#[rstest]
#[case::still_on(true, true, Some(5))]
#[case::turned_on(false, true, Some(NOW))]
#[case::turned_off(true, false, None)]
fn a_monitor_stays_on_since_when_it_was_turned_on(
    #[case] before: bool,
    #[case] after: bool,
    #[case] since: Option<i64>,
) {
    let mut old = parse(&monitor(&json!({"enabled": before}))).unwrap();
    old.enabled = old.enabled.map(|_| 5);
    let new = parse(&monitor(&json!({"enabled": after}))).unwrap();
    assert_eq!(new.replacing(&old).enabled, since);
}

#[rstest]
#[case::name(json!({"name": null}), "Monitor name is null")]
#[case::schedule(json!({"schedule": null}), "Monitor schedule is null")]
#[case::enabled(
    json!({"enabled": "x"}),
    "Failed to parse value [x] as only [true] or [false] are allowed."
)]
#[case::kind(
    json!({"monitor_type": "ppl_monitor"}),
    "Monitor type [ppl_monitor] is not supported by Edgewit: use query_level_monitor, bucket_level_monitor, \
     cluster_metrics_monitor, doc_level_monitor"
)]
#[case::two_inputs(json!({"inputs": [{}, {}]}), "Monitors can only have 1 search input.")]
#[case::other_input(
    json!({"inputs": [{"doc_level_input": {}}]}),
    "This input is not supported by Edgewit: use [search] or [uri]"
)]
#[case::no_indices(json!({"inputs": [{"search": {}}]}), "[indices] of a search input is missing")]
#[case::index(
    json!({"inputs": [{"search": {"indices": [""]}}]}),
    "[indices] must be a list of names"
)]
#[case::query(
    json!({"inputs": [{"search": {"indices": ["a"], "query": 1}}]}),
    "[query] must be an object"
)]
#[case::cluster_monitor_with_a_search(
    json!({"monitor_type": "cluster_metrics_monitor"}),
    "A cluster_metrics_monitor needs a [uri] input"
)]
#[case::bucket_monitor_with_an_api(
    json!({"monitor_type": "bucket_level_monitor", "triggers": [], "inputs": [{"uri": {}}]}),
    "A bucket_level_monitor needs a [search] input"
)]
#[case::other_api(
    json!({"inputs": [{"uri": {"path": "_cat/indices"}}]}),
    "A monitor cannot look at [_cat/indices] in Edgewit: use _cluster/health, _cluster/stats, _cluster/settings, \
     _nodes/stats"
)]
#[case::api_with_params(
    json!({"inputs": [{"uri": {"path": "_cluster/health", "path_params": "logs"}}]}),
    "[path_params] of a uri input is not supported by Edgewit"
)]
#[case::document_monitor_with_a_search(
    json!({"monitor_type": "doc_level_monitor", "triggers": []}),
    "A doc_level_monitor needs a [doc_level_input] input"
)]
#[case::document_monitor_with_another_trigger(
    json!({"monitor_type": "doc_level_monitor"}),
    "Incompatible trigger [t1] for monitor type [doc_level_monitor]"
)]
#[case::trigger_of_documents(
    json!({"triggers": [documents_trigger("a")]}),
    "Incompatible trigger [d1] for monitor type [query_level_monitor]"
)]
#[case::trigger_of_another_kind(
    json!({"monitor_type": "bucket_level_monitor"}),
    "Incompatible trigger [t1] for monitor type [bucket_level_monitor]"
)]
#[case::the_same_trigger_twice(
    json!({"triggers": [trigger("a"), trigger("b"), trigger("a")]}),
    "Duplicate trigger ids are not allowed"
)]
#[case::too_many_triggers(
    json!({"triggers": (0..11).map(|id| trigger(&id.to_string())).collect::<Vec<_>>()}),
    "The current cluster settings only allow up to 10 triggers per monitor."
)]
fn a_monitor_that_cannot_be_used_is_refused(#[case] more: Value, #[case] reason: &str) {
    assert_eq!(parse(&monitor(&more)), Err(Refusal::bad(reason)));
}

#[test]
fn a_monitor_has_at_most_ten_triggers() {
    let triggers: Vec<Value> = (0..10).map(|id| trigger(&id.to_string())).collect();
    let monitor = parse(&monitor(&json!({"triggers": triggers}))).unwrap();
    assert_eq!(monitor.triggers.len(), 10);
}

#[rstest]
#[case::path(json!({"path": "/_nodes/stats/"}), "_nodes/stats")]
#[case::url(json!({"url": "http://localhost:9200/_cluster/stats"}), "_cluster/stats")]
#[case::type_alone(json!({"api_type": "CLUSTER_SETTINGS"}), "_cluster/settings")]
fn an_api_is_found_by(#[case] uri: Value, #[case] expected: &str) {
    let monitor = parse(&monitor(&json!({"inputs": [{"uri": uri}]}))).unwrap();
    assert!(matches!(monitor.input, Some(Input::Api { path, .. }) if path == expected));
}

#[test]
fn messages_see_the_monitor_without_its_triggers() {
    let model = parse(&monitor(&json!({}))).unwrap().model("m1", 3);
    assert_eq!(
        (&model["_id"], &model["_version"]),
        (&json!("m1"), &json!(3))
    );
    assert_eq!(model["name"], "errors");
    assert_eq!(model.get("triggers"), None);
}

#[test]
fn a_search_is_about_the_time_of_the_run() {
    let query =
        json!({"query": {"range": {"t": {"gte": "{{period_start}}", "lt": "{{period_end}}"}}}});
    let template = Template::parse(&query.to_string()).unwrap();
    let expected = json!({"query": {"range": {"t": {"gte": "5", "lt": "9"}}}});
    assert_eq!(body(&template, 5, 9), Ok(expected));
}

#[test]
fn a_search_that_is_no_json_says_so() {
    let template = Template::parse("{\"a\": {{zz}}}").unwrap();
    assert!(
        body(&template, 0, 0)
            .unwrap_err()
            .starts_with("the query is no JSON: ")
    );
}

#[rstest]
#[case::search(json!({}), &["logs"])]
#[case::documents(
    json!({"monitor_type": "doc_level_monitor", "triggers": [], "inputs": [{"doc_level_input": {"indices": ["a", "b"]}}]}),
    &["a", "b"]
)]
#[case::api(
    json!({"monitor_type": "cluster_metrics_monitor", "inputs": [{"uri": {"path": "_cluster/health"}}]}),
    &[]
)]
fn a_monitor_names_its_indices(#[case] more: Value, #[case] expected: &[&str]) {
    let monitor = parse(&monitor(&more)).unwrap();
    assert_eq!(monitor.indices(), expected);
}

#[test]
fn a_monitor_names_each_aggregation_of_its_triggers_once() {
    let over = |id: &str, parent: &str| {
        json!({"bucket_level_trigger": {
            "id": id,
            "name": id,
            "severity": "1",
            "condition": {
                "buckets_path": {"n": "_count"},
                "parent_bucket_path": parent,
                "script": {"source": "params.n > 0"},
            },
            "actions": [],
        }})
    };
    let triggers = [over("1", "hosts"), over("2", "areas"), over("3", "hosts")];
    let more = json!({"monitor_type": "bucket_level_monitor", "triggers": triggers});
    let monitor = parse(&monitor(&more)).unwrap();
    assert_eq!(monitor.parents().collect::<Vec<_>>(), ["areas", "hosts"]);
}
