//! Findings that belong together (ADR 0424), compared with OpenSearch 3.10.1.

use rstest::rstest;
use serde_json::{Value, json};

use super::{App, FAILED, detector, id_of, sigma};

/// All of time.
const ALL: &str = "?start_timestamp=0&end_timestamp=99999999999999";

impl App {
    /// Makes an index with a detector for logs of the type `log_type`, which finds each document with a failed event.
    async fn watch(&self, log_type: &str) {
        let field = json!({"type": "keyword"});
        let mappings = json!({"properties": {"ip": field, "src": field, "event": field}});
        self.ok(
            &format!("PUT /{log_type}"),
            Some(json!({"mappings": mappings})),
        )
        .await;
        let request = format!("POST ~/rules?category={log_type}");
        let (_, rule) = self.send(&request, Some(sigma(log_type, FAILED))).await;
        let mut watcher = detector(log_type, &[&id_of(&rule)]);
        watcher["detector_type"] = json!(log_type);
        watcher["inputs"][0]["detector_input"]["indices"] = json!([log_type]);
        watcher["triggers"] = json!([]);
        self.ok("POST ~/detectors", Some(watcher)).await;
    }

    async fn correlation(&self, name: &str, queries: Value) -> String {
        let rule = json!({"name": name, "correlate": queries});
        id_of(&self.ok("POST ~/correlation/rules", Some(rule)).await)
    }

    /// Writes a document with a failed event, and answers the id of its finding.
    async fn fails(&self, log_type: &str, id: &str, field: &str, value: &str) -> String {
        let document = json!({"event": "failed", field: value});
        self.ok(
            &format!("PUT /{log_type}/_doc/{id}?refresh=true"),
            Some(document),
        )
        .await;
        let found = self
            .findings(&format!("?detectorType={log_type}&searchString={id}"), 1)
            .await;
        found[0]["id"].as_str().expect("an id").to_owned()
    }

    /// The pairs once there are `count`.
    async fn pairs(&self, count: usize) -> Vec<Value> {
        let request = format!("GET ~/correlations{ALL}");
        for _ in 0..200 {
            let answer = self.ok(&request, None).await;
            let pairs = answer["findings"].as_array().expect("a list");
            if pairs.len() >= count {
                return pairs.clone();
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        panic!("no {count} pairs")
    }
}

fn by_field() -> Value {
    json!([
        {"index": "network", "category": "network", "field": "src"},
        {"index": "dns", "category": "dns", "field": "ip"},
    ])
}

#[tokio::test]
async fn findings_about_the_same_address_belong_together() {
    let app = App::start().await;
    app.watch("network").await;
    app.watch("dns").await;
    let same = app.correlation("same address", by_field()).await;
    let queries = json!([
        {"index": "dns", "category": "dns", "query": "ip:1.1.1.1"},
        {"index": "network", "category": "network", "query": "src:9.9.9.9"},
    ]);
    let known = app.correlation("known addresses", queries).await;
    // Its index is not there, so it finds nothing, and the others go on.
    let nowhere = json!([{"index": "nowhere", "category": "dns", "field": "ip"}]);
    app.correlation("nowhere to look", nowhere).await;
    let broken = json!([{"index": "dns", "category": "dns", "query": "ip:("}]);
    app.correlation("broken query", broken).await;

    let net = app.fails("network", "n1", "src", "1.1.1.1").await;
    let other = app.fails("network", "n2", "src", "9.9.9.9").await;
    let dns = app.fails("dns", "d1", "ip", "1.1.1.1").await;
    let mut pairs = app.pairs(2).await;
    pairs.sort_by_key(|pair| pair["finding2"] != json!(net));
    let pair = |before: &str, rule: &str| {
        json!({
            "finding1": dns,
            "logType1": "dns",
            "finding2": before,
            "logType2": "network",
            "rules": [rule],
        })
    };
    assert_eq!(pairs, [pair(&net, &same), pair(&other, &known)]);

    // The other one is near through the one from `dns`.
    let request = format!("GET ~/findings/correlate?finding={net}&detector_type=network");
    let near = app.ok(&request, None).await;
    let near = near["findings"].as_array().expect("a list");
    assert_eq!(near.len(), 2, "{near:?}");
    let found = near
        .iter()
        .find(|one| one["finding"] == json!(dns))
        .expect("the one from dns");
    assert_eq!(found["detector_type"], "dns");
    assert!(
        found["score"]
            .as_f64()
            .is_some_and(|score| score > 0.0 && score <= 1.0)
    );
    let closest = app.ok(&format!("{request}&nearby_findings=1"), None).await;
    assert!(
        closest["findings"]
            .as_array()
            .is_some_and(|found| !found.is_empty())
    );
    let nothing = app.ok(&format!("{request}&time_window=-1"), None).await;
    assert_eq!(nothing, json!({"findings": []}));

    let before = app.ok("GET ~/correlations?end_timestamp=1", None).await;
    assert_eq!(before, json!({"findings": []}));
    let lately = app.ok("GET ~/correlations", None).await;
    assert_eq!(lately["findings"].as_array().map(Vec::len), Some(2));
}

/// Without a start, `GET correlations` goes five minutes back.
#[tokio::test]
async fn pairs_of_the_last_five_minutes_are_shown() {
    let app = App::start().await;
    let index = ".opensearch-sap-correlation-history-2026.01.01-1";
    let id = json!({"type": "keyword"});
    let mappings =
        json!({"properties": {"timestamp": {"type": "date"}, "finding1": id, "finding2": id}});
    app.ok(
        &format!("PUT /{index}"),
        Some(json!({"mappings": mappings})),
    )
    .await;
    let since = std::time::SystemTime::UNIX_EPOCH.elapsed();
    let now = since.expect("a time after 1970").as_millis();
    for minutes in [4, 6] {
        let pair = json!({
            "finding1": format!("{minutes} minutes ago"),
            "finding2": "another",
            "timestamp": u64::try_from(now).expect("a time") - minutes * 60_000,
        });
        let request = format!("PUT /{index}/_doc/{minutes}?refresh=true");
        app.ok(&request, Some(pair)).await;
    }

    let lately = app.ok("GET ~/correlations", None).await;
    let shown = json!([{"finding1": "4 minutes ago", "finding2": "another"}]);
    assert_eq!(lately, json!({"findings": shown}));
}

#[tokio::test]
async fn rules_are_kept_and_found() {
    let app = App::start().await;
    let nothing = app.ok("DELETE ~/correlation/rules/nope", None).await;
    assert_eq!(nothing, json!({"acknowledged": true}));
    let rule = |name: &str| json!({"name": name, "correlate": by_field()});
    let shown = |name: &str| json!({"name": name, "correlate": by_field(), "time_window": 300_000, "trigger": null});
    for name in ["mine one", "mine two"] {
        let kept = app
            .ok("PUT ~/correlation/rules/mine", Some(rule(name)))
            .await;
        assert_eq!(
            kept,
            json!({"_id": "mine", "_version": 1, "rule": shown(name)})
        );
    }
    let (status, made) = app
        .call("POST ~/correlation/rules", Some(rule("other")))
        .await;
    assert_eq!((status.as_u16(), &made["rule"]), (201, &shown("other")));

    let search = json!({"query": {"match": {"name": "two"}}});
    let found = app
        .ok("POST ~/correlation/rules/_search", Some(search))
        .await;
    assert_eq!(found["hits"]["total"]["value"], 1);
    let hit = &found["hits"]["hits"][0];
    assert_eq!(hit["_index"], ".opensearch-sap-correlation-rules-config");
    assert_eq!((&hit["_id"], &hit["_version"]), (&json!("mine"), &json!(2)));
    assert_eq!(hit["_source"], shown("mine two"));

    let gone = app.ok("DELETE ~/correlation/rules/mine", None).await;
    assert_eq!(gone, json!({"acknowledged": true}));
    let all = json!({"query": {"match_all": {}}});
    let left = app.ok("POST ~/correlation/rules/_search", Some(all)).await;
    assert_eq!(left["hits"]["total"]["value"], 1);
}

#[tokio::test]
async fn there_is_a_most_of_rules() {
    let app = App::start().await;
    for id in 0..100 {
        let rule = json!({"name": "a rule"});
        app.ok(&format!("PUT ~/correlation/rules/{id}"), Some(rule))
            .await;
    }
    let rule = || Some(json!({"name": "a rule"}));
    let refused = app.refused("POST ~/correlation/rules", rule()).await;
    let reason = "illegal_argument_exception: There can be at most 100 correlation rules";
    assert_eq!(refused, (400, reason.to_owned()));
    app.ok("PUT ~/correlation/rules/7", rule()).await;
}

#[rstest]
#[case::no_finding(
    "GET ~/findings/correlate",
    None,
    400,
    "illegal_argument_exception: Missing finding"
)]
#[case::no_type(
    "GET ~/findings/correlate?finding=x",
    None,
    400,
    "illegal_argument_exception: Missing detectorType"
)]
// OpenSearch answers a 500 to these two.
#[case::unknown(
    "GET ~/findings/correlate?finding=x&detector_type=dns",
    None,
    404,
    "status_exception: Finding x of the type dns is not found"
)]
#[case::none_near(
    "GET ~/findings/correlate?finding=x&detector_type=dns&nearby_findings=0",
    None,
    400,
    "illegal_argument_exception: [nearby_findings] must be greater than 0"
)]
#[case::window(
    "GET ~/findings/correlate?finding=x&detector_type=dns&time_window=x",
    None,
    400,
    "illegal_argument_exception: Failed to parse long parameter [time_window] with value [x]"
)]
#[case::start(
    "GET ~/correlations?start_timestamp=x",
    None,
    400,
    "illegal_argument_exception: Failed to parse long parameter [start_timestamp] with value [x]"
)]
#[case::unknown_parameter(
    "GET ~/correlations?foo=1",
    None,
    400,
    "illegal_argument_exception: request [/_plugins/_security_analytics/correlations] contains unrecognized parameter: [foo]"
)]
#[case::search_without_body(
    "POST ~/correlation/rules/_search",
    None,
    400,
    "parse_exception: request body or source parameter is required"
)]
#[case::rule(
    "POST ~/correlation/rules",
    Some(json!({"name": "a rule", "correlate": 3})),
    400,
    "illegal_argument_exception: [correlate] must be a list"
)]
#[tokio::test]
async fn requests_that_cannot_be_used_are_refused(
    #[case] request: &str,
    #[case] body: Option<Value>,
    #[case] status: u16,
    #[case] reason: &str,
) {
    let app = App::start().await;
    let (answered, told) = app.call(request, body).await;
    let error = &told["error"];
    let text = |name: &str| error[name].as_str().unwrap_or_default();
    let told = format!("{}: {}", text("type"), text("reason"));
    assert_eq!((answered.as_u16(), told.as_str()), (status, reason));
}
