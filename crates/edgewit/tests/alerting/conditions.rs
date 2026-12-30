//! Scripts of a monitor that need more than the monitor: params, and stored ones.

use serde_json::{Value, json};

use super::{App, with};

#[tokio::test]
async fn a_message_and_a_condition_have_params() {
    let app = App::start().await;
    let monitor = with(|monitor| {
        let trigger = &mut monitor["triggers"][0]["query_level_trigger"];
        trigger["condition"]["script"] = json!({
            "source": "ctx.results[0].hits.total.value > params.most",
            "params": {"most": 1.5},
        });
        trigger["actions"][0]["message_template"] = json!({
            "source": "{{team}}: {{ctx.trigger.name}}",
            "params": {"team": "ops"},
        });
    });
    let id = app.create(monitor).await;
    app.run(&id).await;
    assert_eq!(app.heard(), ["ops: many"]);
}

/// The monitor that asks the stored script `few` about each host.
fn over_hosts() -> Value {
    json!({
        "name": "hosts",
        "monitor_type": "bucket_level_monitor",
        "enabled": false,
        "schedule": {"period": {"interval": 1, "unit": "MINUTES"}},
        "inputs": [{"search": {"indices": ["logs"], "query": {"size": 0, "aggs": {"hosts": {
            "terms": {"field": "host.keyword"},
        }}}}}],
        "triggers": [{"bucket_level_trigger": {
            "id": "B",
            "name": "any",
            "severity": "2",
            "condition": {
                "buckets_path": {"n": "_count"},
                "parent_bucket_path": "hosts",
                "script": {"id": "few", "params": {"most": 1}},
                "filter": {"exclude": ["h1"]},
            },
            "actions": [],
        }}],
    })
}

#[tokio::test]
async fn a_stored_script_picks_buckets_from_when_it_is_there() {
    let app = App::start().await;
    let id = app.create(over_hosts()).await;
    let answer = app.run(&id).await;
    assert_eq!(
        answer["trigger_results"]["B"]["error"],
        "unable to find script [few] in cluster state"
    );

    let script = json!({"script": {"lang": "painless", "source": "params.n <= params.most"}});
    app.ok("PUT /_scripts/few", Some(script)).await;
    let answer = app.run(&id).await;
    let picked = &answer["input_results"]["results"][0]["aggregations"]["B"];
    assert_eq!(picked["bucket_indices"], json!([0, 2]), "{answer}");
}
